//! Best-effort sleep inhibition while a GhostLink run is active.
//!
//! The daemon spawns `systemd-inhibit --what=sleep --who=GhostLink
//! --why="Active OpenCode run" --mode=block cat` with piped stdin and
//! `/dev/null` stdout/stderr. Keeping the stdin pipe open keeps `cat` (and the
//! logind inhibitor) alive; closing it lets `cat` exit and releases the lock.
//! The child receives a cleared environment with a minimal `PATH` so daemon
//! secrets or credentials never reach it. Failures are non-fatal and logged
//! with static metadata only; runs and final delivery never wait on the
//! inhibitor.

use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghost_link_store::Store;

use crate::dialogue::lock_store;
use crate::lifecycle::ShutdownSignal;
use crate::notify::io_error_kind;

/// `systemd-inhibit --what` value.
pub(crate) const INHIBIT_WHAT: &str = "sleep";
/// `systemd-inhibit --who` value.
pub(crate) const INHIBIT_WHO: &str = "GhostLink";
/// `systemd-inhibit --why` value.
pub(crate) const INHIBIT_WHY: &str = "Active OpenCode run";
/// `systemd-inhibit --mode` value.
pub(crate) const INHIBIT_MODE: &str = "block";
/// Holder command kept alive by an open stdin pipe.
pub(crate) const INHIBIT_HOLDER: &str = "cat";
/// Production active-run polling interval.
pub(crate) const DEFAULT_INHIBIT_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Grace period for a released child to exit before it is killed.
const RELEASE_GRACE: Duration = Duration::from_secs(5);
const CHILD_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Command description for starting a sleep inhibitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InhibitCommand {
    program: PathBuf,
    args: Vec<String>,
}

impl InhibitCommand {
    /// Builds the production `systemd-inhibit ... cat` command.
    pub(crate) fn systemd() -> Self {
        Self {
            program: PathBuf::from("systemd-inhibit"),
            args: vec![
                format!("--what={INHIBIT_WHAT}"),
                format!("--who={INHIBIT_WHO}"),
                format!("--why={INHIBIT_WHY}"),
                format!("--mode={INHIBIT_MODE}"),
                INHIBIT_HOLDER.to_owned(),
            ],
        }
    }

    /// Builds a test command without invoking real `systemd-inhibit` or polkit.
    #[cfg(test)]
    pub(crate) fn for_test(program: impl Into<PathBuf>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }
}

struct ActiveChild {
    child: Child,
    stdin: Option<ChildStdin>,
}

struct ReleasingChild {
    child: Child,
    deadline: Instant,
}

/// State machine supervising at most one active inhibitor child.
pub(crate) struct SleepInhibitor {
    command: InhibitCommand,
    active: Option<ActiveChild>,
    releasing: Option<ReleasingChild>,
    failed_while_active: bool,
    release_grace: Duration,
    #[cfg(test)]
    spawn_attempts: u32,
}

impl SleepInhibitor {
    /// Creates an inhibitor using the supplied command.
    pub(crate) fn new(command: InhibitCommand) -> Self {
        Self {
            command,
            active: None,
            releasing: None,
            failed_while_active: false,
            release_grace: RELEASE_GRACE,
            #[cfg(test)]
            spawn_attempts: 0,
        }
    }

    /// Creates the production sleep inhibitor.
    pub(crate) fn systemd() -> Self {
        Self::new(InhibitCommand::systemd())
    }

    /// Overrides the release grace period for tests.
    #[cfg(test)]
    pub(crate) fn with_release_grace(mut self, grace: Duration) -> Self {
        self.release_grace = grace;
        self
    }

    /// Returns whether an inhibitor child is currently active.
    #[cfg(test)]
    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    fn note_spawn_attempt(&mut self) {
        #[cfg(test)]
        {
            self.spawn_attempts += 1;
        }
    }

    fn spawn_child(&mut self) {
        let mut command = Command::new(&self.command.program);
        command
            .args(&self.command.args)
            .env_clear()
            .env("PATH", CHILD_PATH)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match command.spawn() {
            Ok(mut child) => {
                let stdin = child.stdin.take();
                self.note_spawn_attempt();
                let child_pid = child.id();
                self.active = Some(ActiveChild { child, stdin });
                tracing::info!(child_pid, "sleep inhibitor active");
            }
            Err(error) => {
                self.note_spawn_attempt();
                tracing::warn!(
                    error_kind = io_error_kind(&error),
                    "failed to start sleep inhibitor; continuing without sleep lock"
                );
            }
        }
    }

    fn check_active_exit(&mut self) {
        let wait_result = match self.active.as_mut() {
            Some(active) => Some(active.child.try_wait()),
            None => None,
        };
        match wait_result {
            None => {}
            Some(Ok(Some(status))) => {
                tracing::warn!(
                    exit_code = ?status.code(),
                    success = status.success(),
                    "sleep inhibitor exited early; continuing without sleep lock"
                );
                self.active = None;
                self.failed_while_active = true;
            }
            Some(Ok(None)) => {}
            Some(Err(error)) => {
                tracing::warn!(
                    error_kind = io_error_kind(&error),
                    "failed to check sleep inhibitor status"
                );
                if let Some(mut active) = self.active.take() {
                    drop(active.stdin.take());
                    reap_blocking(active.child);
                }
                self.failed_while_active = true;
            }
        }
    }

    fn reap_releasing(&mut self) {
        let wait_result = match self.releasing.as_mut() {
            Some(releasing) => Some(releasing.child.try_wait()),
            None => None,
        };
        match wait_result {
            None => {}
            Some(Ok(Some(_))) => {
                self.releasing = None;
            }
            Some(Ok(None)) => {
                let expired = self
                    .releasing
                    .as_ref()
                    .is_some_and(|releasing| Instant::now() >= releasing.deadline);
                if expired && let Some(releasing) = self.releasing.take() {
                    reap_blocking(releasing.child);
                    tracing::warn!("sleep inhibitor did not exit after release; killed");
                }
            }
            Some(Err(error)) => {
                tracing::warn!(
                    error_kind = io_error_kind(&error),
                    "failed to check released sleep inhibitor"
                );
                if let Some(releasing) = self.releasing.take() {
                    reap_blocking(releasing.child);
                }
            }
        }
    }

    fn finish_releasing_now(&mut self) {
        if let Some(mut releasing) = self.releasing.take()
            && !matches!(releasing.child.try_wait(), Ok(Some(_)))
        {
            reap_blocking(releasing.child);
        }
    }

    fn release_active(&mut self) {
        let Some(mut active) = self.active.take() else {
            return;
        };
        drop(active.stdin.take());
        match active.child.try_wait() {
            Ok(Some(_)) => {
                tracing::info!("sleep inhibitor released");
            }
            Ok(None) => {
                self.releasing = Some(ReleasingChild {
                    child: active.child,
                    deadline: Instant::now() + self.release_grace,
                });
                tracing::info!("sleep inhibitor release requested");
            }
            Err(error) => {
                tracing::warn!(
                    error_kind = io_error_kind(&error),
                    "failed to check sleep inhibitor status during release"
                );
                reap_blocking(active.child);
            }
        }
    }

    /// Reconciles desired inhibitor state with the current active-run state.
    ///
    /// Spawns at most one child while active, releases it when idle, and does
    /// not retry a failed or early-exited child until the next idle-to-active
    /// transition. Never panics or blocks.
    pub(crate) fn reconcile(&mut self, active: bool) {
        self.reap_releasing();
        if active {
            self.check_active_exit();
            if self.active.is_some() || self.failed_while_active {
                return;
            }
            self.finish_releasing_now();
            self.spawn_child();
            if self.active.is_none() {
                self.failed_while_active = true;
            }
        } else {
            self.failed_while_active = false;
            self.release_active();
        }
    }

    async fn finish_child(mut child: Child, grace: Duration) {
        let deadline = Instant::now() + grace;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        reap_blocking(child);
                        tracing::warn!("sleep inhibitor did not exit after release; killed");
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Err(error) => {
                    tracing::warn!(
                        error_kind = io_error_kind(&error),
                        "failed to check sleep inhibitor status during shutdown"
                    );
                    reap_blocking(child);
                    return;
                }
            }
        }
    }

    /// Releases the inhibitor and waits (bounded by the grace period) for the
    /// child to exit, killing and reaping it if necessary.
    pub(crate) async fn shutdown(&mut self) {
        self.failed_while_active = false;
        if let Some(mut active) = self.active.take() {
            drop(active.stdin.take());
            Self::finish_child(active.child, self.release_grace).await;
            tracing::info!("sleep inhibitor released");
        }
        if let Some(releasing) = self.releasing.take() {
            Self::finish_child(releasing.child, self.release_grace).await;
        }
    }
}

fn reap_blocking(mut child: Child) {
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for SleepInhibitor {
    fn drop(&mut self) {
        if let Some(mut active) = self.active.take() {
            drop(active.stdin.take());
            reap_blocking(active.child);
        }
        if let Some(releasing) = self.releasing.take() {
            reap_blocking(releasing.child);
        }
    }
}

/// Background monitor tying sleep inhibition to `store.active_runs()`.
pub(crate) struct InhibitMonitor {
    store: Arc<Mutex<Store>>,
    inhibitor: SleepInhibitor,
    poll_interval: Duration,
}

impl InhibitMonitor {
    /// Creates the production monitor (1-second poll, `systemd-inhibit`).
    pub(crate) fn new(store: Arc<Mutex<Store>>) -> Self {
        Self {
            store,
            inhibitor: SleepInhibitor::systemd(),
            poll_interval: DEFAULT_INHIBIT_POLL_INTERVAL,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_inhibitor(mut self, inhibitor: SleepInhibitor) -> Self {
        self.inhibitor = inhibitor;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_poll_interval(mut self, poll_interval: Duration) -> Self {
        self.poll_interval = poll_interval;
        self
    }

    /// Runs until shutdown, releasing the inhibitor and reaping the child on
    /// exit.
    pub(crate) async fn run(mut self, mut shutdown: ShutdownSignal) {
        let mut store_error_logged = false;
        loop {
            if shutdown.is_requested() {
                break;
            }
            let active_result = {
                let store = lock_store(&self.store);
                store.active_runs().map(|runs| !runs.is_empty())
            };
            match active_result {
                Ok(active) => {
                    if store_error_logged {
                        tracing::info!("sleep inhibitor active-run check recovered");
                        store_error_logged = false;
                    }
                    self.inhibitor.reconcile(active);
                }
                Err(_) => {
                    if !store_error_logged {
                        tracing::warn!(
                            error_kind = "store_error",
                            "failed to inspect active runs for sleep inhibitor"
                        );
                        store_error_logged = true;
                    }
                }
            }
            tokio::select! {
                () = shutdown.requested() => break,
                () = tokio::time::sleep(self.poll_interval) => {}
            }
        }
        self.inhibitor.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use ghost_link_core::RunStatus;
    use ghost_link_store::Store;
    use tempfile::tempdir;

    use super::*;
    use crate::lifecycle::shutdown_channel;
    use crate::test_support::{LogCapture, wait_for};

    fn cat_inhibitor() -> SleepInhibitor {
        SleepInhibitor::new(InhibitCommand::for_test("/bin/cat", &[]))
            .with_release_grace(Duration::from_millis(500))
    }

    #[test]
    fn command_uses_expected_systemd_inhibit_arguments() {
        let command = InhibitCommand::systemd();
        assert_eq!(command.program, PathBuf::from("systemd-inhibit"));
        assert_eq!(
            command.args,
            vec![
                "--what=sleep",
                "--who=GhostLink",
                "--why=Active OpenCode run",
                "--mode=block",
                "cat",
            ]
        );
    }

    #[tokio::test]
    async fn spawn_resolves_relative_program_and_clears_inherited_environment() {
        let dir = tempdir().expect("tempdir");
        let out = dir.path().join("env.log");
        let script = dir.path().join("env-check.sh");
        fs::write(&script, "#!/bin/sh\nenv > \"$1\"\ncat >/dev/null\n").expect("script");
        let script_str = script.to_str().expect("script path").to_owned();
        let out_str = out.to_str().expect("out path").to_owned();
        let mut inhibitor = SleepInhibitor::new(InhibitCommand::for_test(
            "/bin/sh",
            &[&script_str, &out_str],
        ))
        .with_release_grace(Duration::from_millis(500));
        inhibitor.reconcile(true);
        assert!(inhibitor.is_active());
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if fs::read_to_string(&out).is_ok_and(|text| !text.is_empty()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let contents = fs::read_to_string(&out).expect("env output");
        assert!(
            contents
                .lines()
                .any(|line| line == format!("PATH={CHILD_PATH}")),
            "{contents}"
        );
        assert!(!contents.contains("HOME="), "{contents}");
        inhibitor.shutdown().await;

        // Relative program names resolve through the child's minimal PATH.
        let mut relative = SleepInhibitor::new(InhibitCommand::for_test("cat", &[]))
            .with_release_grace(Duration::from_millis(500));
        relative.reconcile(true);
        assert!(relative.is_active());
        relative.shutdown().await;
    }

    #[tokio::test]
    async fn active_spawns_once_idle_releases_and_new_active_spawns_again() {
        let mut inhibitor = cat_inhibitor();
        inhibitor.reconcile(true);
        assert!(inhibitor.is_active());
        assert_eq!(inhibitor.spawn_attempts, 1);
        let first_pid = inhibitor
            .active
            .as_ref()
            .map(|active| active.child.id())
            .expect("child pid");

        inhibitor.reconcile(true);
        inhibitor.reconcile(true);
        assert!(inhibitor.is_active());
        assert_eq!(inhibitor.spawn_attempts, 1);
        assert_eq!(
            inhibitor.active.as_ref().map(|active| active.child.id()),
            Some(first_pid)
        );

        inhibitor.reconcile(false);
        assert!(!inhibitor.is_active());
        inhibitor.reconcile(false);
        inhibitor.shutdown().await;
        assert!(inhibitor.releasing.is_none());

        inhibitor.reconcile(true);
        assert!(inhibitor.is_active());
        assert_eq!(inhibitor.spawn_attempts, 2);
        inhibitor.shutdown().await;
        assert!(!inhibitor.is_active());
        assert!(inhibitor.releasing.is_none());
    }

    #[tokio::test]
    async fn spawn_failure_is_safe_and_retries_only_after_idle_transition() {
        let logs = LogCapture::start();
        let mut inhibitor = SleepInhibitor::new(InhibitCommand::for_test(
            "/nonexistent/ghostlink-inhibitor-does-not-exist",
            &[],
        ))
        .with_release_grace(Duration::from_millis(200));

        inhibitor.reconcile(true);
        assert!(!inhibitor.is_active());
        assert!(inhibitor.failed_while_active);
        assert_eq!(inhibitor.spawn_attempts, 1);

        inhibitor.reconcile(true);
        inhibitor.reconcile(true);
        assert_eq!(inhibitor.spawn_attempts, 1, "no spawn spam while active");

        inhibitor.reconcile(false);
        assert!(!inhibitor.failed_while_active);
        inhibitor.reconcile(true);
        assert_eq!(inhibitor.spawn_attempts, 2);
        assert!(!inhibitor.is_active());
        inhibitor.shutdown().await;

        let captured = logs.contents();
        assert!(
            captured.contains("failed to start sleep inhibitor"),
            "{captured}"
        );
        assert!(captured.contains("error_kind=\"not_found\""), "{captured}");
        assert!(
            !captured.contains("/nonexistent/ghostlink-inhibitor-does-not-exist"),
            "{captured}"
        );
    }

    #[tokio::test]
    async fn early_exit_is_logged_with_status_and_not_respawned_while_active() {
        let logs = LogCapture::start();
        let mut inhibitor = SleepInhibitor::new(InhibitCommand::for_test("/bin/false", &[]))
            .with_release_grace(Duration::from_millis(200));
        inhibitor.reconcile(true);
        assert_eq!(inhibitor.spawn_attempts, 1);

        let deadline = Instant::now() + Duration::from_secs(2);
        while inhibitor.active.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            inhibitor.reconcile(true);
        }
        assert!(inhibitor.active.is_none(), "early exit must be detected");
        assert!(inhibitor.failed_while_active);
        assert_eq!(inhibitor.spawn_attempts, 1);

        inhibitor.reconcile(true);
        assert_eq!(inhibitor.spawn_attempts, 1);

        inhibitor.reconcile(false);
        inhibitor.reconcile(true);
        assert_eq!(inhibitor.spawn_attempts, 2);
        inhibitor.shutdown().await;

        let captured = logs.contents();
        assert!(
            captured.contains("sleep inhibitor exited early"),
            "{captured}"
        );
        assert!(captured.contains("exit_code=Some(1)"), "{captured}");
        assert!(captured.contains("success=false"), "{captured}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn shutdown_releases_and_reaps_active_child_without_zombie() {
        let mut inhibitor = cat_inhibitor();
        inhibitor.reconcile(true);
        let pid = inhibitor
            .active
            .as_ref()
            .map(|active| active.child.id())
            .expect("child pid");
        assert!(
            std::path::Path::new(&format!("/proc/{pid}")).exists(),
            "child should be running"
        );

        tokio::time::timeout(Duration::from_secs(2), inhibitor.shutdown())
            .await
            .expect("inhibitor shutdown releases promptly");
        assert!(!inhibitor.is_active());
        assert!(inhibitor.releasing.is_none());
        assert!(
            !std::path::Path::new(&format!("/proc/{pid}")).exists(),
            "child must be reaped"
        );
    }

    #[tokio::test]
    async fn monitor_tracks_active_runs_and_releases_on_idle_and_shutdown() {
        let dir = tempdir().expect("tempdir");
        let script = dir.path().join("fake-inhibitor.sh");
        let marker = dir.path().join("marker.log");
        fs::write(
            &script,
            "#!/bin/sh\nprintf 'start\\n' >> \"$1\"\ncat >/dev/null\nprintf 'stop\\n' >> \"$1\"\n",
        )
        .expect("write fake script");
        let script_str = script.to_str().expect("script path").to_owned();
        let marker_str = marker.to_str().expect("marker path").to_owned();
        let command = InhibitCommand::for_test("/bin/sh", &[&script_str, &marker_str]);
        let inhibitor = SleepInhibitor::new(command).with_release_grace(Duration::from_millis(500));
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let first_run = lock_store(&store)
            .create_run(101, "ses_one", Some("msg_one"), 1)
            .expect("create first run");
        let monitor = InhibitMonitor::new(Arc::clone(&store))
            .with_inhibitor(inhibitor)
            .with_poll_interval(Duration::from_millis(10));
        let (handle, signal) = shutdown_channel();
        let task = tokio::spawn(monitor.run(signal));

        wait_for(Duration::from_secs(2), || {
            count_lines(&marker, "start") >= 1
        })
        .await;
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(count_lines(&marker, "start"), 1, "no duplicate spawn");

        lock_store(&store)
            .transition_run(first_run.id, RunStatus::Done, 2)
            .expect("finish first run");
        wait_for(Duration::from_secs(2), || count_lines(&marker, "stop") >= 1).await;

        lock_store(&store)
            .create_run(102, "ses_two", Some("msg_two"), 3)
            .expect("create second run");
        wait_for(Duration::from_secs(2), || {
            count_lines(&marker, "start") >= 2
        })
        .await;

        handle.trigger();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("monitor stops")
            .expect("join monitor");
        assert_eq!(count_lines(&marker, "stop"), 2);
        assert_eq!(
            lock_store(&store).active_runs().expect("runs").len(),
            1,
            "shutdown does not rewrite persisted runs"
        );
    }

    fn count_lines(path: &std::path::Path, needle: &str) -> usize {
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == needle)
            .count()
    }
}
