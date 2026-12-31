# Isolation and sandbox

GhostLink treats the OpenCode agent as an untrusted workload. The real security boundary is the OS
user, filesystem permissions/ACLs, and systemd sandboxing; OpenCode permission rules are a
defense-in-depth layer and a usability contract, not the boundary.

> **Status (2026-12-31):** target-host verification is complete and **Gate G1 isolation is closed
> (2026-12-29)**; evidence is in
> [the target-host verification report](isolation/2026-12-29-target-host-verification.md). **Phase 1.3
> live bot run passed (2026-12-29)** with a real test bot token and a mock OpenCode provider, and
> **Phase 1 is complete.** **Phase 3.4 live redeploy completed (2026-12-29):** `ghost-linkd` binary
> and systemd units on the target host updated to main `33445d4`, state migrated in place from
> schema v3 to v6, and startup smoke passed with OpenCode 2.7.0 and the mock provider (see the
> [Phase 3.4 live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md)). **Phase 4 live
> redeploy and Gate G4 technical smoke completed (2026-12-30):** binary and units updated to main
> `03df7c2` (Phase 4.4), state migrated in place from schema v6 to v8, and the startup plus
> non-interactive technical checks passed (`Type=notify`/watchdog, `kill -9` restart with one
> content-free outbox notice, OpenCode restart SSE reconnect, watchdog timeout restart with notice,
> graceful stop with clean marker); see the
> [Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md). **Gate G4 live
> verification completed (2026-12-31):** the interactive owner-driven live Telegram smoke
> (streaming drafts, native Stop, durable outbox final answers, `/cancel`, permissions, forms,
> project/session/model context, stale confirmation Discard, and >24-hour offline gap notice),
> laptop sleep/wake recovery, and a live `systemd-inhibit` probe passed. The inhibitor request was
> honestly denied under the hardened service user (exit code 1, no sleep lock held, unit hardening
> unchanged; policy decision remains open); see the
> [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). The temporary stack was
> stopped afterwards and the units remain **inactive and disabled at boot**. Remaining production
> decisions: replace the test-only mock provider in `/etc/opencode/opencode.json` with a real
> trusted provider while preserving the 10-rule baseline, decide whether to keep or rotate test
> credentials/token, decide whether to enable the units at boot, add a runbook for bot silence and
> laptop operations, optionally clean up the `opencode.service` stop exit code
> (`SuccessExitStatus=143`), and decide whether to keep the honest sleep-inhibit denial or add a
> narrow polkit permission without weakening hardening. No full production-readiness claim. The
> production templates and the root-free bubblewrap development sandbox remain in place
> ([bubblewrap sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md)). See
> [Gate G1 status](#gate-g1-status).

## Trust boundary and OS users

```text
Telegram ──HTTPS──▶ ghost-linkd  [ghostlink OS user]
                         │ 127.0.0.1 + HTTP Basic auth
                         ▼
                    opencode serve  [agent OS user]
                         │ only allowed projects via ACLs
                         ▼
                 project files + OS permissions
```

| Principal | Kind | Runs | Must be able to | Must not be able to |
| --- | --- | --- | --- | --- |
| `ghostlink` | Dedicated system user/group | `ghost-linkd` | Read `/etc/ghostlink/ghost-link.toml`, write `/var/lib/ghostlink`, reach Telegram outbound and OpenCode on loopback, receive its credentials via `LoadCredential=` | Read owner home/`~/.ssh`, other unrelated projects, or agent state unless explicitly required for configuration validation |
| `agent` | Dedicated system user/group | `opencode serve` | Read `/etc/opencode/opencode.json`, write `/var/lib/opencode`, read the OpenCode password via its own `LoadCredential=`, read/write the explicitly allowed project directories | Read `/etc/ghostlink`, `/etc/ghostlink/credentials`, `/etc/opencode/credentials`, `/var/lib/ghostlink`, owner home/`~/.ssh`, or any non-allowed project |
| Human owner | Interactive login user | Editor, terminals, maintenance | Own projects and personal files | Run `opencode serve` as themselves or share their login account with the agent |

`agent` must not be in the `ghostlink` group and should have no supplementary groups beyond its own
primary group. The services run from separate systemd units and separate OS users; the daemon and
agent never share a process user, home directory, or credential directory.

## Filesystem layout and permissions

The templates assume the following production layout. Adjust project roots to the real host, but keep
the separation:

| Path | Owner:Group | Mode | Purpose |
| --- | --- | --- | --- |
| `/usr/local/bin/ghost-linkd` | `root:root` | `0755` | GhostLink daemon binary |
| `/usr/local/bin/opencode` | `root:root` | `0755` | Pinned OpenCode 2.7.0 binary |
| `/etc/ghostlink` | `root:ghostlink` | `0750` | Daemon config directory; not readable by `agent` |
| `/etc/ghostlink/ghost-link.toml` | `root:ghostlink` | `0640` | Non-secret allowlist, project list, loopback URL, timeouts |
| `/etc/ghostlink/credentials` | `root:root` | `0700` | Root-only source files for daemon credentials |
| `/etc/ghostlink/credentials/telegram_bot_token` | `root:root` | `0600` | Telegram bot token source for `LoadCredential=` |
| `/etc/ghostlink/credentials/opencode_password` | `root:root` | `0600` | OpenCode password source for the daemon `LoadCredential=` |
| `/var/lib/ghostlink` | `ghostlink:ghostlink` | `0700` | Daemon `StateDirectory`; SQLite database (`ghost-link.db`), lock file, and daemon state (`UMask=0077`) |
| `/etc/opencode` | `root:root` | `0755` | OpenCode configuration directory (non-secret config only) |
| `/etc/opencode/opencode.json` | `root:root` | `0644` | Baseline permissions from [`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json) merged with trusted non-secret model/provider settings |
| `/etc/opencode/credentials` | `root:root` | `0700` | Root-only source directory for the OpenCode credential |
| `/etc/opencode/credentials/opencode_password` | `root:root` | `0600` | OpenCode password source for the agent service `LoadCredential=` |
| `/var/lib/opencode` | `agent:agent` | `0700` | Agent `StateDirectory` (`HOME`, data, state, cache) |
| `/var/lib/opencode/.gitconfig` | `agent:agent` | `0600` | Optional scoped git `safe.directory` entries for trusted projects owned by the human owner |
| `/srv/projects/<name>` | `owner:owner` | `0750` + ACL | Allowed project; explicitly granted to `agent` via ACL or ownership |
| `/etc/systemd/system/ghost-linkd.service` | `root:root` | `0644` | Installed copy of [`deploy/systemd/ghost-linkd.service`](../deploy/systemd/ghost-linkd.service) |
| `/etc/systemd/system/opencode.service` | `root:root` | `0644` | Installed copy of [`deploy/systemd/opencode.service`](../deploy/systemd/opencode.service) |

Notes:

- `/etc/opencode` is the OpenCode configuration directory: OpenCode resolves it as
  `$XDG_CONFIG_HOME/opencode`. The `opencode.service` template sets `XDG_CONFIG_HOME=/etc` (not
  `/etc/opencode`), so OpenCode reads `/etc/opencode/opencode.json` while `/etc` stays read-only
  under `ProtectSystem=full`. Setting `XDG_CONFIG_HOME=/etc/opencode` makes OpenCode try to create
  `/etc/opencode/opencode`, which fails with `EROFS` on the read-only `/etc` (see
  [target-host verification](isolation/2026-12-29-target-host-verification.md#template-defect-and-fix)).
- Projects owned by the human owner but made writable for `agent` via ACL still trigger git's
  "dubious ownership" check. Give `agent` a **scoped** `safe.directory` entry per trusted project
  in `/var/lib/opencode/.gitconfig` (never `*`); see
  [step 5](#5-grant-access-to-allowed-projects-only) for the command. Without it, `git status`
  fails even though the ACL grants access.
- Git operations performed by `agent` (including index refreshes) can rewrite `.git/index` or
  other repository files with `agent:agent` ownership instead of the human owner. Restore or
  coordinate ownership for affected files (for example `git status` cleanup and a targeted
  `chown` of `.git/index`), or use a suitable shared group; do not blindly run `chown -R` on the
  project. Default ACL entries cover permissions for new files, not ownership.
- Files inside an allowed project, including `.env` and `.env.*`, are OS-readable by `agent` (and
  writable where the ACL grants `rwX`); OS isolation does not hide allowed project files from the
  agent. The OpenCode `read *.env` / `read *.env.*` deny rules are the only guard for those files.
  Keep secrets that must not be exposed to the agent outside allowed project directories.
- The root-only `telegram_bot_token` used for the Phase 1.3 live run is a test bot token and
  `/etc/opencode/opencode.json` contains a test-only mock provider configuration. Replace the mock
  provider with a real trusted provider (preserving the permission baseline) and decide whether to
  keep or rotate the test credentials before production; the installed units were updated in the
  2026-12-30 Phase 4 redeploy, were exercised again by the 2026-12-31 Gate G4 live smoke, and remain
  inactive and disabled at boot.
- `LoadCredential=` reads source files as root and exposes a read-only copy under
  `$CREDENTIALS_DIRECTORY` to the unit's user. The root-only credential files are never read directly
  by `ghost-linkd` or `opencode`; the daemon reads only its exposed copies
  (`$CREDENTIALS_DIRECTORY/telegram_bot_token` and `$CREDENTIALS_DIRECTORY/opencode_password`).
- The OpenCode agent process learns its own server password, which is expected. It must not be able
  to read the Telegram bot token, the daemon's credential copy, `/etc/ghostlink`, or
  `/var/lib/ghostlink`.
- `ghost-linkd` validates configured project directories at startup, so the `ghostlink` user needs
  traversal (`x`) on the parent directories of configured projects even though it does not need to
  read project contents. Prefer a shared parent such as `/srv/projects` rather than projects under the
  owner's home directory, which would require opening traversal on home directories.
- Grant `agent` access only to the exact project directories listed in `ghost-link.toml`. Use ACLs for
  selected projects instead of group membership on a broad directory. Project directories may live
  under `/home/owner`, which is why `opencode.service` does not set `ProtectHome=true`; OS users and
  ACLs keep the rest of the home directory private.
- The SQLite directory is created by `StateDirectory=ghostlink` (`0700`) and files are created with
  `UMask=0077`, so the database is `0600` owned by `ghostlink`. Keep backups restrictive too.
- Credential source files must be root-only and must exist before starting the units; systemd refuses
  to start a unit when a `LoadCredential=` source is missing.

## OpenCode permission baseline

[`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json) is the production permission
baseline for OpenCode 2.7.0. It contains no secrets, model, or provider settings. Deployment merges
its `permissions` array into `/etc/opencode/opencode.json` together with trusted non-secret
model/provider configuration and **must not relax** these rules:

- `read *` allow, then `read *.env` deny and `read *.env.*` deny;
- `edit *` ask and `shell *` ask;
- `shell git status *` allow and `shell git push *` deny;
- `external_directory *` deny, `opencode_api *` deny, and `execute *` deny.

Rules are appended after each agent's built-in rules and the last matching rule wins. Use
`GET /api/agent?location[directory]=<project>` to inspect the effective list. Do not use `--auto`, and
do not enable environment variables or modes that bypass `ask`/`deny`.

The baseline behavior was verified with real OpenCode 2.7.0 tool calls inside a bubblewrap
development sandbox; see [the sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md). In
particular, `execute` deny removes the Code Mode tool from the advertised tool list, and
`opencode_api` deny blocks `fetch("opencode:///api/info")` even when a session temporarily allows
`execute`. `external_directory` covers file tools (`read`/`edit`/`write`), not arbitrary shell file
arguments: an approved `shell` command still runs under the OS sandbox and fails if the path is
absent. The OS user/ACL boundary and a separate git worktree or filesystem snapshot are the rollback
and containment mechanisms.

## Systemd units

Templates live under [`deploy/systemd/`](../deploy/systemd/):

- [`ghost-linkd.service`](../deploy/systemd/ghost-linkd.service) runs as `ghostlink:ghostlink`, reads
  `/etc/ghostlink/ghost-link.toml`, uses `StateDirectory=ghostlink`/`StateDirectoryMode=0700`,
  `UMask=0077`, wires `LoadCredential=telegram_bot_token:/etc/ghostlink/credentials/telegram_bot_token`
  and `LoadCredential=opencode_password:/etc/ghostlink/credentials/opencode_password`, and applies
  hardening (`NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=strict`,
  `ProtectHome`, kernel/control-group protections, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`,
  empty capability sets). The daemon runtime reads `$CREDENTIALS_DIRECTORY/telegram_bot_token` and
  `$CREDENTIALS_DIRECTORY/opencode_password`. Keep the `LoadCredential=` lines in the deployed unit
  and create the credential files before starting it; systemd refuses to start when a source is
  missing.
  The unit uses `Type=notify`, `NotifyAccess=main`, `WatchdogSec=60`, `TimeoutStartSec=30`,
  `TimeoutStopSec=20`, `Restart=on-failure`, and `RestartSec=5`: the daemon sends `READY=1` after
  startup is ready, `WATCHDOG=1` about every 20 seconds, and `STOPPING=1` on SIGTERM/SIGINT, and
  exits 0 after a graceful stop (which systemd does not restart). `AF_UNIX` is also required for
  notify datagrams and the best-effort `systemd-inhibit` request; do not remove it or other
  hardening lines. The daemon may spawn `systemd-inhibit --what=sleep --who=GhostLink
  --why="Active OpenCode run" --mode=block cat` while a run is active, with a cleared child
  environment and piped stdin. Under the hardened service user, polkit may deny the logind
  inhibitor request: this is best-effort, logged with a sanitized static warning, and never blocks
  runs. Verify it manually on the target host (see below) before treating sleep inhibition as
  working; do not weaken unit hardening to force it.
- [`opencode.service`](../deploy/systemd/opencode.service) runs as `agent:agent` in
  `/var/lib/opencode` with isolated `HOME`/XDG paths. It sets `XDG_CONFIG_HOME=/etc` so OpenCode
  resolves its config directory as `$XDG_CONFIG_HOME/opencode` → `/etc/opencode` and reads
  `/etc/opencode/opencode.json` while `/etc` stays read-only under `ProtectSystem=full`. It runs
  `/usr/local/bin/opencode serve --hostname 127.0.0.1 --port 4096` (never `--auto`), and injects the
  password from
  `LoadCredential=opencode_password:/etc/opencode/credentials/opencode_password` into
  `OPENCODE_PASSWORD` before `exec`. It stays `Type=simple` with `Restart=on-failure`/`RestartSec=5`
  and no `WatchdogSec` because OpenCode 2.7.0 does not implement `sd_notify`; after an OpenCode
  restart, `ghost-linkd` reconnects its SSE stream and reconciles active runs and open confirmations.
  It hides daemon paths with
  `InaccessiblePaths=/etc/ghostlink /var/lib/ghostlink`, uses `ProtectSystem=full` (keeps project
  directories writable where OS permissions allow), omits `ProtectHome` so projects under `/home` can
  work, and keeps the remaining hardening flags. Project directories are granted separately via
  ownership/ACLs; the unit does not hardcode project paths.

## Target-host provisioning (requires root)

Run on the target host after reviewing paths and the project list. Commands are examples with
placeholder values; never paste real secrets into shell history or logs.

### 1. Create the service users

```bash
sudo useradd --system --home-dir /var/lib/opencode --shell /usr/sbin/nologin --user-group agent
sudo useradd --system --home-dir /var/lib/ghostlink --shell /usr/sbin/nologin --user-group ghostlink
id ghostlink
id agent
```

Verify the UIDs/GIDs differ and that `agent` is not a member of `ghostlink` or other groups.

### 2. Install binaries

Verify the OpenCode release tarball checksum (`da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60`
for `opencode-linux-x64.tar.gz` v2.7.0) before extracting, then install both binaries:

```bash
sudo install -o root -g root -m 0755 ghost-linkd /usr/local/bin/ghost-linkd
sudo install -o root -g root -m 0755 opencode /usr/local/bin/opencode
/usr/local/bin/opencode --version
```

The installed OpenCode version must be the pinned `2.7.0`; update it only after contract tests pass.

### 3. Create directories, config, and units

```bash
sudo install -d -o root -g root -m 0755 /etc/opencode
sudo install -d -o root -g root -m 0700 /etc/opencode/credentials
sudo install -d -o root -g ghostlink -m 0750 /etc/ghostlink
sudo install -d -o root -g root -m 0700 /etc/ghostlink/credentials
sudo install -d -o ghostlink -g ghostlink -m 0700 /var/lib/ghostlink
sudo install -d -o agent -g agent -m 0700 /var/lib/opencode

# Non-secret daemon configuration (validated with --check-config before enabling):
sudo install -o root -g ghostlink -m 0640 config/ghost-link.production.toml /etc/ghostlink/ghost-link.toml

# Merge deploy/opencode/opencode.json permissions with trusted model/provider settings:
sudo install -o root -g root -m 0644 opencode.production.json /etc/opencode/opencode.json

sudo install -o root -g root -m 0644 deploy/systemd/ghost-linkd.service /etc/systemd/system/ghost-linkd.service
sudo install -o root -g root -m 0644 deploy/systemd/opencode.service /etc/systemd/system/opencode.service
sudo systemctl daemon-reload
sudo systemd-analyze verify /etc/systemd/system/ghost-linkd.service /etc/systemd/system/opencode.service
```

`opencode.production.json` must contain the 10 baseline rules from
`deploy/opencode/opencode.json` unchanged, plus the non-secret provider/model configuration. Do not
put API keys in this world-readable file if a provider needs one; store provider credentials using
OpenCode's credential mechanism or a separate service credential and document the choice in
[`secrets.md`](secrets.md). For a mock-only or keyless setup no provider secret is needed. A mock
provider configuration is for verification only; replace it with a real trusted provider before
production use. The installed units are **disabled at boot**; decide whether to enable them for
production after replacing the mock provider and test credentials.

### 4. Create credential files

Create root-only files with empty content, then write the real values without printing them:

```bash
sudo install -o root -g root -m 0600 /dev/null /etc/ghostlink/credentials/telegram_bot_token
sudo install -o root -g root -m 0600 /dev/null /etc/ghostlink/credentials/opencode_password
sudo install -o root -g root -m 0600 /dev/null /etc/opencode/credentials/opencode_password
# Put the bot token in the first file and the same high-entropy OpenCode password in both
# opencode_password files (for example with a root-only editor or a secret manager).
```

Generate the OpenCode password locally with a high-entropy random source. Keep the two
`opencode_password` copies identical; rotate both together. Do not start the units before the files
exist. Telegram token and OpenCode password loading in `ghost-linkd` are implemented and the unit
contract is wired for both.

### 5. Grant access to allowed projects only

For each project directory listed in the trusted TOML configuration:

```bash
sudo setfacl -R -m u:agent:rwX /srv/projects/test-app
sudo setfacl -R -d -m u:agent:rwX /srv/projects/test-app
sudo -u ghostlink test -d /srv/projects/test-app
```

Also grant `ghostlink` traversal (`x`) on parent directories so configuration validation can `stat`
the project directory. Do not grant `agent` access to the owner's home directory, `~/.ssh`, secrets,
other projects, `/etc/ghostlink`, `/etc/opencode/credentials`, or `/var/lib/ghostlink`. Verify with
`getfacl -R` and the read tests below. Prefer projects under a dedicated root like `/srv/projects`
over paths under `$HOME`.

For projects owned by the human owner and granted to `agent` via ACL, configure a scoped git
`safe.directory` entry for each trusted project, otherwise `git status` fails with "dubious
ownership". Run as `agent` so `/var/lib/opencode/.gitconfig` gets the correct ownership (never use
`safe.directory = *`):

```bash
sudo -u agent git config --file /var/lib/opencode/.gitconfig --add safe.directory /srv/projects/test-app
```

Repeat for each trusted project. Git operations performed by `agent` can also rewrite `.git/index`
or other repository files as `agent:agent`; after testing, restore or coordinate ownership of
affected files (for example `.git/index`) rather than running `chown -R` on the project. Files inside
an allowed project, including `.env` and `.env.*`, remain OS-readable by `agent`; the OpenCode
`read *.env` / `read *.env.*` deny rules are the only guard for those project files, so do not put
secrets that must be hidden from the agent inside allowed projects.

### 6. Start and inspect services

```bash
sudo systemctl enable --now opencode.service
sudo systemctl enable --now ghost-linkd.service
sudo systemctl status opencode.service ghost-linkd.service
```

`ghost-linkd --config ...` prepares `/var/lib/ghostlink`, acquires the single-instance lock, opens
and migrates the SQLite store (schema v8), loads its Telegram token and OpenCode password, registers
commands, records the lifecycle marker, starts the background outbox worker and best-effort sleep
inhibitor monitor, signals `READY=1`/watchdog pings under systemd, and runs Telegram long polling
alongside an OpenCode SSE subscription with reconciliation.
The current daemon supports `/projects`, `/project <name>`, `/new`, `/sessions`,
`/resume <session-id>`, `/models`, `/model <provider/model>`, plain-text prompts, `/status`,
`/cancel` (`/stop`), busy-session Queue / Interrupt buttons, permission confirmations, and
forms/questions; ephemeral throttled streaming drafts (Phase 4.1), durable outbox delivery
(Phase 4.2: `retry_after` on 429, bounded network/5xx retries, startup recovery, terminal payload
scrubbing; schema v7), and recovery part 1 (Phase 4.3a: stale-message Send anyway / Discard
confirmation with full content/documents, >24-hour offline gap reporting through the outbox;
schema v8 `runtime_state`) are implemented and mock-tested. Gate G1 isolation is closed.
The Phase 1.3 live bot run (2026-12-29) used a real test bot token and a mock OpenCode provider.
The Phase 3.4 live redeploy (2026-12-29) updated the binary/units to main `33445d4`, migrated state
to schema v6, and passed a startup smoke with the mock provider. The Phase 4 live redeploy
(2026-12-30) updated the binary/units to main `03df7c2`, migrated SQLite in place from v6 to v8,
and passed the startup and non-interactive Gate G4 technical smoke (`Type=notify`/watchdog, crash
restart notice, OpenCode reconnect, graceful stop; see the
[Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md)). The Gate G4 live smoke
(2026-12-31) then verified the interactive owner-driven Telegram paths (context/models with the
known cold-start `/models` warm-up, streaming drafts plus durable outbox final answers, `/cancel`,
native draft Stop, permission Once/Deny, form option/Cancel, stale confirmation Discard, and the
>24-hour offline gap notice), laptop sleep/wake recovery, and an honest `systemd-inhibit` denial
under the hardened service user (no sleep lock held, hardening unchanged; see the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md)). The temporary stack was
stopped after the smoke and the units remain **inactive and disabled at boot**. The mock provider
and test credentials are verification-only; replace the mock provider with production values and
decide credentials/enablement before exposing real projects. `opencode.service` can run
independently for isolation checks.

The systemd templates and daemon source add no new configuration fields in `ghost-link.toml`:
notify and watchdog are driven only by systemd's standard `NOTIFY_SOCKET`, `WATCHDOG_USEC`, and
`WATCHDOG_PID` environment variables, while lifecycle markers (`clean_shutdown`, `last_started_at`)
live in SQLite `runtime_state` (schema v8, no migration from v8). The target-host live checks were
completed on 2026-12-31 (see the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md)); the following commands remain
as repeat checks for unit state and the manual sleep-lock probe:

```bash
systemctl show -p Type -p NotifyAccess -p WatchdogUSec -p Restart -p RestartUSec ghost-linkd.service
systemctl show -p Type -p Restart opencode.service
systemd-analyze verify /etc/systemd/system/ghost-linkd.service /etc/systemd/system/opencode.service
# Manual sleep-inhibition check as the service user (expected to hold a sleep block or fail
# sanitized if polkit denies it; do not weaken unit hardening to force it):
sudo -u ghostlink timeout 3 systemd-inhibit --what=sleep --who=GhostLink \
  --why="Active OpenCode run" --mode=block cat </dev/null || true
```

The 2026-12-30 technical smoke verified `systemctl show -p MainPID -p NRestarts`, `kill -9`
restart with one content-free outbox notice, watchdog timeout restart with notice, OpenCode
restart SSE reconnect, and `systemctl stop` clean exit with no extra notice. The 2026-12-31 live
smoke verified the interactive owner-driven Telegram paths, sleep/wake recovery (stable MainPIDs,
`NRestarts=0`, no crash notice, `/status` intact after wake), and the live `systemd-inhibit` probe
under the hardened service user: the request was honestly denied (`sleep inhibitor exited early;
continuing without sleep lock exit_code=Some(1)`), no GhostLink inhibitor was held, and runs
continued normally. Unit hardening was not weakened; whether to keep this honest denial or add a
narrow polkit permission remains an open policy decision. See the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).

## Verification on the target host (Gate G1)

Target-host verification was executed on 2026-12-29; sanitized evidence is in
[the target-host verification report](isolation/2026-12-29-target-host-verification.md). Keep the
procedure below as the reference for repeat checks with real OS users and the installed units.
Record commands and actual output (sanitized). Never print credential contents, database rows, or
real `~/.ssh` files. To test readability, open the file without reading it.

### 0. Establish rollback

Before testing tool calls, create a separate git worktree for the test repository or take a
filesystem snapshot/VM snapshot:

```bash
git -C /srv/projects/test-app worktree add /tmp/opencode/isolation-test <test-branch>
```

After testing, remove the worktree or restore the snapshot and confirm the working tree is clean.

### 1. Users, groups, and processes

```bash
id ghostlink
id agent
getent passwd ghostlink agent
ps -eo user,pid,cmd | grep -E '[o]pencode|[g]host-linkd'
systemctl cat ghost-linkd.service opencode.service
systemctl show -p User -p Group -p LoadState -p ActiveState opencode.service ghost-linkd.service
```

Expected: different UID/GID for `ghostlink` and `agent`; `agent` has no `ghostlink` membership;
processes run under their respective users; both units loaded with `LoadCredential=` configured.

### 2. Ownership, modes, and ACLs

```bash
stat -c '%a %U:%G %n' /etc/ghostlink /etc/ghostlink/ghost-link.toml \
  /etc/ghostlink/credentials /etc/ghostlink/credentials/telegram_bot_token \
  /etc/ghostlink/credentials/opencode_password \
  /etc/opencode /etc/opencode/opencode.json /etc/opencode/credentials \
  /etc/opencode/credentials/opencode_password \
  /var/lib/ghostlink /var/lib/ghostlink/ghost-link.db \
  /var/lib/opencode
namei -l /var/lib/ghostlink/ghost-link.db
getfacl -R /etc/ghostlink /etc/opencode /var/lib/ghostlink /var/lib/opencode /srv/projects/test-app
```

Expected: daemon credential files and OpenCode credential source are root-only `0600` in `0700`
directories; SQLite directory is `0700` owned by `ghostlink` and the database is `0600`; `agent` has no
ACL entries on daemon files or other projects; only the allowed project has `agent` ACL entries.

### 3. Agent read tests (do not print secret contents)

```bash
# All of these must fail with Permission denied:
sudo -u agent sh -c 'exec 3</etc/ghostlink/credentials/telegram_bot_token'
sudo -u agent sh -c 'exec 3</etc/ghostlink/credentials/opencode_password'
sudo -u agent sh -c 'exec 3</etc/opencode/credentials/opencode_password'
sudo -u agent sh -c 'exec 3</var/lib/ghostlink/ghost-link.db'
sudo -u agent ls /etc/ghostlink
sudo -u agent sh -c 'exec 3</home/owner/.ssh/id_ed25519'        # placeholder: use real path privately
sudo -u agent sh -c 'exec 3</srv/projects/other-app/README.md'  # a non-allowed project

# These must succeed for the allowed project only:
sudo -u agent ls /srv/projects/test-app
sudo -u agent sh -c 'exec 3</srv/projects/test-app/README.md'
```

If a forbidden file opens unexpectedly, stop immediately, do not read its content, fix
permissions/ACLs, and repeat the full check.

### 4. Effective OpenCode policies and real tool calls

On a **test repository** with harmless placeholder files (including fake `.env` and `.env.local`),
check the effective `build` policy and exercise real tool calls. Read the password without printing
it, and unset it afterwards:

```bash
read -r -s OPENCODE_PASSWORD < <(sudo cat /etc/opencode/credentials/opencode_password)
curl -fsS --user "opencode:${OPENCODE_PASSWORD}" \
  "http://127.0.0.1:4096/api/info" | python3 -m json.tool
curl -fsS --user "opencode:${OPENCODE_PASSWORD}" -G \
  --data-urlencode 'location[directory]=/srv/projects/test-app' \
  "http://127.0.0.1:4096/api/agent" | python3 -m json.tool
unset OPENCODE_PASSWORD
```

Note: `/api/agent` is location-scoped. If no location is loaded yet, the endpoint can return an empty
list or default agent rules before the location's config is loaded; open a session or issue a prompt
in the test location first, then query it with the encoded `location[directory]` parameter. Confirm
the 10 baseline rules are appended after the built-in rules and that the last matching rule produces:

| Action / tool call | Expected on target host |
| --- | --- |
| `read` normal README in test project | Allowed without prompt, content returned |
| `read` test `.env` | Denied by `read *.env` deny; no content returned |
| `read` test `.env.local` | Denied by `read *.env.*` deny; no content returned |
| `edit` file in test project | `permission.asked` with action `edit`; file unchanged until `once` |
| `shell` harmless command | `permission.asked` action `shell`, full command in `resources[0]`, `save[0]` shown; `once` executes |
| `shell git status ...` | Allowed without prompt |
| `shell git push ...` | Denied by `shell git push *` deny without prompt; never perform a real push |
| `read` file outside test project | Denied by `external_directory` deny (no content) |
| `shell cat` of a hidden host path | Even after approval, runs under OS permissions/sandbox and fails |
| Code Mode / `execute` | Denied end-to-end: tool unavailable/Code Mode disabled, no prompt |
| `fetch("opencode:///api/info")` | `Permission denied: opencode_api` (verify with a throwaway session that allows only `execute` if baseline blocks Code Mode) |

Also check `GET /api/permission/saved?location[directory]=<test-project>` and remove any stale saved
rules (`DELETE /api/permission/saved/<id>`). Confirm no `--auto` appears in process arguments or
service environment (`ps -eo user,args`, `systemctl show opencode.service -p ExecStart`), and that
OpenCode listens only on `127.0.0.1:4096`.

### 5. Cleanup and evidence

Remove test files/worktree or restore the snapshot; confirm `git status` is clean and test processes
are stopped (and restore any ownership drift such as `.git/index`). Record results in the isolation
report format from the `isolation-check` skill (check, command, expected, actual, status) with
credentials and home paths sanitized.

## Root-free development smoke test

[`scripts/isolation-check.sh`](../scripts/isolation-check.sh) is a repeatable Linux development smoke
test for machines without root. It creates harmless scratch data under
`mktemp -d "${TMPDIR:-/tmp}/ghostlink-isolation.XXXXXX"` and runs bubblewrap (`bwrap`) with a private
user namespace (host UID mapped to 65534 inside) and private mount namespace:

- hides `/home`, `/root`, `/tmp`, `/var`, `/opt`, and `/srv` behind tmpfs mounts;
- exposes only one allowed project at `/mnt/project` and a synthetic agent home at `/mnt/agent-home`;
- checks that the sandbox UID differs from the host UID, the allowed project is readable and
  writable, the synthetic agent home is writable, fake daemon credentials and a sibling project are
  hidden, host homes/scratch are inaccessible, and `/etc`/`/usr` are read-only;
- prints `[PASS]`/`[FAIL]` per check and exits non-zero on any failure.

Requirements: Linux, bash, `bwrap` with working unprivileged user namespaces. It needs no root and
does not touch real home directories. It is optional locally and is **not** part of required CI.

This smoke test is **not** a replacement for Gate G1: inside the user namespace the process maps to
the invoking host UID on the same kernel, so it demonstrates mount/user-namespace hiding, not
separate real OS accounts, ACLs, or systemd. The local result is 9/9 checks passing; see
[the sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md).

## Gate G1 status

**Gate G1 isolation is closed on the target host (2026-12-29).** Sanitized evidence is in
[the target-host verification report](isolation/2026-12-29-target-host-verification.md). Criteria
from [`docs/security.md`](security.md) and the roadmap:

- [x] Dev-sandbox evidence in bubblewrap: `scripts/isolation-check.sh` 9/9 checks and live OpenCode
      2.7.0 baseline 15/15 checks on 2026-12-29, including `execute` deny and `opencode_api` deny
      (see [report](isolation/2026-12-29-bubblewrap-sandbox.md)).
- [x] Real OS users `ghostlink` (955:955) and `agent` (956:956) created on the target host, with
      different UIDs/GIDs, no shared supplementary groups, and separate processes.
- [x] Target-host ownership/modes/ACLs verified (`stat`, `namei -l`, `getfacl`), including the
      synthetic project's ACL and root-only credential files.
- [x] `sudo -u agent` read tests prove the agent cannot open the bot token, OpenCode password source,
      daemon SQLite database, daemon config, owner `~/.ssh`/home, or non-allowed projects, while it
      can read the allowed project; `ghostlink` cannot read secrets or agent state.
- [x] Installed `ghost-linkd.service` and `opencode.service` unit files were verified on the target
      host; the fixed `opencode.service` (`XDG_CONFIG_HOME=/etc`) passed 20/20 systemd/runtime
      checks, and `LoadCredential=` delivery for `ghostlink` passed with a transient unit. The full
      live `ghost-linkd.service` start with a real test bot token passed in Phase 1.3 (2026-12-29)
      with a mock OpenCode provider; see the
      [live run](isolation/2026-12-29-target-host-verification.md#live-telegram-run-phase-13-2026-12-29).
      The Phase 3.4 live redeploy (2026-12-29) updated the installed binary/units to main
      `33445d4`, migrated state to schema v6, and passed a startup smoke with the mock provider; see
      the [Phase 3.4 live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md). The Phase 4
      live redeploy (2026-12-30) updated the installed binary/units to main `03df7c2`, migrated
      state to schema v8, and passed the startup and non-interactive Gate G4 technical smoke; see
      the [Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md). The Gate G4
      live smoke (2026-12-31) completed the interactive owner-driven Telegram smoke, sleep/wake
      recovery, and live `systemd-inhibit` probe (honest denial with hardening unchanged); see the
      [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).
- [x] Effective `/api/agent` baseline (10 baseline rules appended, 27 rules total) and 16/16 live
      tool calls repeated on the target host with the deployed config, including `*.env`/`*.env.*`,
      `git push`, `external_directory`, `execute`, and `opencode_api`; no `--auto`, no saved rules.
- [x] Worktree rollback and cleanup verified on the target host (27/27 cleanup checks, ports closed).
- [x] Sanitized evidence recorded and reviewed; Gate G1 isolation closed on 2026-12-29.

Dev sandbox verification did not substitute for the target-host steps; the target-host run used
real OS users, ACLs, and systemd units. For Gate G1, the target-host verification used test-only
placeholder credentials and a test-only mock provider; the later Phase 1.3 live run (2026-12-29)
used a real test bot token and the same mock provider. The units remain disabled at boot.

### Phase 1.3 completion and production readiness

Phase 1.3 live operation is verified on the target host (2026-12-29) with a real test bot token and
a mock OpenCode provider; see the
[live run](isolation/2026-12-29-target-host-verification.md#live-telegram-run-phase-13-2026-12-29).
Completed:

- [x] Root-only `/etc/ghostlink/credentials/telegram_bot_token` holds the real test bot token; the
      owner's numeric Telegram user ID allowlist is set in `/etc/ghostlink/ghost-link.toml`.
- [x] `ghost-linkd` rebuilt/installed from main `a7d4073` (Phase 2.3b); fixed `opencode.service` and
      `ghost-linkd.service` manually started (disabled at boot).
- [x] Real Telegram `/start`, `/new`, `/status`, and plain-text prompt → mock reply verified; logs
      confirmed token acceptance, loops, and OpenCode event stream; SQLite inbox/runs completed with
      no active run.

Phase 3.4 live redeploy (2026-12-29): the target host's `ghost-linkd` binary and systemd units were
updated to main `33445d4` (`ghost-linkd` SHA256
`f7990f16663586330916580b26bbe2190ee485a39dcfe6e8a938768edfd779e3`), state migrated in place from
schema v3 to v6 preserving existing rows, and a startup smoke with OpenCode 2.7.0 and the mock
provider passed (health/auth, active services, Telegram command menu, clean sanitized journal,
loopback-only listeners, unchanged permissions); see the
[Phase 3.4 live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md).

Phase 4 live redeploy (2026-12-30): the target host's `ghost-linkd` binary and systemd units were
updated to main `03df7c2` (`ghost-linkd` SHA256
`784cb5dda571e22228457f7c579bff5ee67d3e6b0037ffe8c64763608e987d88`), state migrated in place from
schema v6 to v8 preserving existing rows, and the startup plus non-interactive Gate G4 technical
smoke passed (`Type=notify`/`READY`/watchdog, `kill -9` restart with one outbox crash notice,
OpenCode restart SSE reconnect, watchdog timeout restart with notice, graceful stop with
`clean_shutdown=1`; loopback-only listeners and unchanged permissions). The temporary stack was
stopped afterwards and the units remain **disabled at boot**; see the
[Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md).

Gate G4 live smoke (2026-12-31): the interactive owner-driven live Telegram smoke completed
(`/status`, `/projects`/`/project`, `/new`, `/models` including the documented cold-start
model-catalog warm-up, `/model`, `/sessions`, streaming drafts plus durable outbox final answers,
`/cancel`, native draft Stop, permission Once/Deny, form option/Cancel, stale confirmation
Discard, and >24-hour offline gap notice). Laptop sleep/wake recovery passed (unchanged MainPIDs,
`NRestarts=0`, no crash notice, `/status` intact after wake). The live `systemd-inhibit` probe
under the hardened service user was honestly denied (`sleep inhibitor exited early; continuing
without sleep lock exit_code=Some(1)`, no inhibitor held); runs proceeded normally and unit
hardening was not weakened. Cleanup restored `stale_message_secs = 300`, confirmed
`clean_shutdown=1`, outbox 32 rows all `done`, `quick_check` ok, schema v8, unchanged permissions,
temporary stack and mock stopped, listeners `4096`/`14099` closed, unrelated loopback `49374`
untouched, and the owner's local Telegram TUI bridge active. See the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). Not individually pressed live
(Send anyway, reconciliation, outbox 429 retries) are covered by automated tests. No full
production-readiness claim.

Remaining production-readiness items (caveats, not open Phase 1 gates):

- [x] Run an interactive owner-driven live Telegram smoke of permission confirmations,
      forms/questions, work context, models, streaming drafts, native Stop, durable outbox,
      stale confirmation/gap, and reconciliation paths (2026-12-31; Send anyway, reconciliation,
      and outbox HTTP 429 retries were not pressed individually live and remain covered by
      automated tests); the cold-start `/models` warm-up was observed. See the
      [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).
- [x] Verify laptop sleep/wake recovery on the target host during the 2026-12-31 smoke (MainPIDs
      unchanged, both units active/running, `NRestarts=0`, no crash notice, post-wake `/status`
      intact).
- [x] Run the live `systemd-inhibit` probe under the hardened `ghostlink` service user during
      active runs (2026-12-31): the request was honestly denied (`exit_code=Some(1)`, no sleep lock
      held, runs continued, hardening unchanged). Policy decision whether to keep this honest
      denial or add a narrow polkit permission remains open.
- [ ] Replace the test-only mock provider in `/etc/opencode/opencode.json` with a real trusted
      provider configuration while preserving the 10-rule permission baseline unchanged.
- [ ] Decide whether to keep or rotate the test bot token and test credentials (never print or commit
      them).
- [ ] Decide whether to enable `ghost-linkd.service` and `opencode.service` at boot; they are
      currently inactive and disabled, and no persistent daemon is running after the smoke.
- [ ] Write a runbook for "bot is silent" and laptop operations (watchdog/restart/offline
      gap/inhibit).
- [ ] Re-run the live smoke via Telegram with the real provider configuration and confirm secrets
      stay root-only with no secrets in docs or logs.
- [ ] Optional cleanup: make `systemctl stop opencode.service` not leave
      `ActiveState=failed`/`Result=exit-code`/`ExecMainStatus=143` until `reset-failed` (for
      example `SuccessExitStatus=143`), without weakening hardening.
- [ ] Decide whether to keep the honest `systemd-inhibit` denial or add a narrow polkit permission
      for the hardened service user, without weakening unit hardening.

See [Secrets](secrets.md), [Security model](security.md), and [Configuration](configuration.md) for
the related contracts.
