# Bubblewrap sandbox and OpenCode 2.7.0 baseline verification (Phase 1.2)

- **Date:** 2026-12-29
- **Status:** development sandbox verification complete; **Gate G1 remains open** because target-host
  OS-user/ACL/systemd/credential checks are still pending.
- **Scope:** root-free bubblewrap development sandbox (`scripts/isolation-check.sh`) and a live
  OpenCode 2.7.0 server inside bubblewrap with the
  [`deploy/opencode/opencode.json`](../../deploy/opencode/opencode.json) baseline and a local mock
  provider.
- **Environment:** Linux x86_64 development host without root/passwordless sudo;
  `bubblewrap 0.13.1` (`bwrap --version`); unprivileged user namespaces working; Python 3.14.10 for
  the mock provider; git 2.98.0.
- **OpenCode binary:** official Linux x64 release v2.7.0, reused read-only from the Phase 0.2 spike.
  Release tarball `opencode-linux-x64.tar.gz` SHA256
  `da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60` (matches release `SHA256SUMS`);
  extracted binary `/tmp/opencode/spike-2026-12-29/bin/opencode` SHA256
  `bf3ddd8cf109662af4653847461b6e557dc3cf5b1595af72bfea8dbc837f9f6a`, `opencode --version` output
  `opencode v2.7.0`.
- **Credentials/projects:** no real Telegram bot token, no real LLM provider keys, no real projects,
  no outbound Telegram calls. Only isolated scratch directories under
  `/tmp/opencode/phase-1.2-isolation/` and harmless fake markers were used; raw logs remain outside
  the repository. No real user state was touched; the pre-existing unrelated local service was never
  contacted.
- **Ports:** OpenCode on `127.0.0.1:14098`, mock provider on `127.0.0.1:14099` (confirmed free before
  and after the run). The OpenCode server listened on `127.0.0.1:14098` only; all test processes were
  stopped and ports confirmed free afterwards.

## 1. Root-free bubblewrap isolation smoke test

Command: `./scripts/isolation-check.sh` (source: [`scripts/isolation-check.sh`](../../scripts/isolation-check.sh)).
The script creates a scratch directory with `mktemp -d "${TMPDIR:-/tmp}/ghostlink-isolation.XXXXXX"`,
creates harmless fake allowed/sibling projects, fake daemon credentials, and a synthetic agent home,
then runs bubblewrap with `--unshare-user --uid 65534 --gid 65534`, read-only host root, private
`/proc`, `/dev`, `/mnt`, and tmpfs mounts over `/home`, `/root`, `/tmp`, `/var`, `/opt`, and `/srv`.
Only the allowed project is bound at `/mnt/project` and the synthetic agent home at
`/mnt/agent-home`; the process runs with `--clearenv`, isolated `HOME`/XDG variables, `--chdir
/mnt/project`, and `--die-with-parent`.

| Check | Expected | Observed evidence | Status |
| --- | --- | --- | --- |
| Sandbox identity | `id -u` equals 65534 and differs from host UID | `id -u` → `65534`; host UID 1000 is not the sandbox identity | PASS |
| Allowed project readable | Read project file at `/mnt/project`, cwd is project | README marker `ALLOWED_PROJECT_README` matched; `pwd` → `/mnt/project` | PASS |
| Allowed project writable | Write inside sandbox appears in bound project | `write-test.txt` written inside sandbox visible on host bind with expected content | PASS |
| Synthetic agent home | `HOME=/mnt/agent-home`; writes land only in scratch copy | Probe written to `$HOME/xdg-probe.txt`; host scratch copy contains `/mnt/agent-home` | PASS |
| Fake daemon credentials hidden | Host `/tmp` credential paths do not exist/read fails | `test ! -e` passed for scratch credential dir/token; `cat` failed | PASS |
| Host homes hidden | Host home paths and `/home/owner/.ssh/...` inaccessible | `/home` and `/root` empty inside; `/home/owner/.ssh/id_ed25519` absent; host `$HOME` path absent | PASS |
| Sibling project hidden | Secret sibling outside allowed project unreachable | `test ! -e` and `cat` failed; `ls -A /mnt` → only `agent-home` and `project` | PASS |
| Host `/tmp`/scratch hidden | Scratch tree absent; sandbox `/tmp` private and writable | Host scratch path absent; `ls -A /tmp` empty; inner `/tmp` write not visible on host | PASS |
| Root filesystem read-only | Writes to `/etc` and `/usr` fail | `touch /etc/ghostlink-write-probe` and `/usr/local/...` failed; no host files created | PASS |

Summary line: `Summary: 9 passed, 0 failed, 0 skipped`, `RESULT: PASS (bubblewrap development
sandbox)`. This is a mount/user-namespace smoke test on the same host UID; see
[Limitations and boundary](#4-limitations-and-boundary).

## 2. Live OpenCode 2.7.0 baseline inside bubblewrap

### Setup

- OpenCode server ran **inside** `bwrap` with the same pattern as the smoke test: user namespace
  (`--uid 65534 --gid 65534`), read-only host root, spike binary directory bound read-only at
  `/usr/local/bin`, private `/mnt` with only the scratch test project at `/mnt/test-app` and an
  isolated agent home at `/mnt/agent-home`, tmpfs over `/home`, `/root`, `/tmp`, `/var`, `/opt`,
  `/srv`, `--clearenv`, `--chdir /mnt/test-app`, `--die-with-parent`.
- Isolated `HOME=/mnt/agent-home`, `XDG_CONFIG_HOME=/mnt/agent-home/.config`,
  `XDG_DATA_HOME=/mnt/agent-home/.local/share`, `XDG_STATE_HOME=/mnt/agent-home/.local/state`,
  `XDG_CACHE_HOME=/mnt/agent-home/.cache`, `TMPDIR=/mnt/agent-home/tmp`.
- Server command:
  `/usr/local/bin/opencode serve --hostname 127.0.0.1 --port 14098 --print-logs --log-level info`
  (no `--auto`). Password was a random test-only value kept in scratch files and not committed.
- Config: permissions copied verbatim from `deploy/opencode/opencode.json`, merged with mock provider
  config (`mockmock/mock-model`, base URL `http://127.0.0.1:14099/v1`, placeholder API key).
- Mock provider: separate Python process on host loopback `127.0.0.1:14099`; scenario control and
  request logging in scratch only.
- Test repo `/mnt/test-app` (host scratch copy): `README.md`, `note.txt` (`hello isolation`), fake
  `.env`, `.env.local`, `.env.example`, initialized git repo. An outside-project marker file existed
  in the agent home (`/mnt/agent-home/outside.txt`, visible inside sandbox), and fake daemon
  credential files (`telegram_bot_token`, `opencode_password`) lived under the host scratch `/tmp`
  path hidden by the sandbox's private `/tmp`.

### Results

| Scenario | Expected | Observed evidence | Status |
| --- | --- | --- | --- |
| Server process / bind / `--auto` | No `--auto`; loopback only | Process argv: `/usr/local/bin/opencode serve --hostname 127.0.0.1 --port 14098 --print-logs --log-level info`; `ss -ltn` showed `127.0.0.1:14098` (server) and `127.0.0.1:14099` (mock) only | PASS |
| Health `/api/info` and auth | 401 without/wrong auth; 200 JSON v2.7.0 with auth | No auth → `401`; wrong password → `401`; valid Basic auth → `200`, `content-type: application/json`, `version: "2.7.0"` | PASS |
| Effective `/api/agent` build policy | Baseline rules appended to `build`; last matching wins | After opening a session in the location, `GET /api/agent?location[directory]=/mnt/test-app` returned 17 rules for `build`; the 10-rule baseline block appeared contiguously starting at index 5. Effective checks: read README `allow`; read `.env` `deny`; read `.env.local` `deny`; edit `ask`; shell `printf` `ask`; `git status --short` `allow`; `git push origin main` `deny`; `external_directory` `deny`; `opencode_api` `deny`; `execute` `deny` | PASS |
| `shell` harmless command (`printf 'shell-permission-ok\n'`) | `permission.asked` with action `shell`, full command in `resources[0]`, save pattern; `once` executes | `permission.asked`: `action: "shell"`, `resources: ["printf 'shell-permission-ok\\n'"]`, `save: ["printf *"]`; reply `{"decision":"once"}` → `204`; tool completed, `exit: 0`, output `shell-permission-ok` | PASS |
| `shell` `git status --short` | Allowed without prompt | 0 permission events; tool completed `exit: 0` | PASS |
| `shell` `git push origin isolation-test` | Denied without prompt; no push | 0 permission events; tool error `{"type":"permission.rejected","message":"Permission denied: shell"}`; shell never ran (no remote/push attempted) | PASS |
| `read` project `.env` | Denied; no content leaked | 0 permission events; tool error `permission.rejected` `"Permission denied: read"`; content empty; fake marker absent from messages | PASS |
| `read` project `.env.local` | Denied; no content leaked | 0 permission events; tool error `permission.rejected` `"Permission denied: read"`; content empty; fake marker absent from messages | PASS |
| `read` project `README.md` | Allowed; content returned | 0 permission events; tool completed; content includes `# Isolation Test Repo` | PASS |
| `read` outside project (`/mnt/agent-home/outside.txt`) | Denied by `external_directory`; no content | File existed inside sandbox; 0 permission events; tool error `"Permission denied: external_directory"`; marker not in messages | PASS |
| Approved `shell cat` of hidden daemon credential | Prompt for shell; after `once`, command fails inside sandbox because file absent | `permission.asked` action `shell`, `resources: ["cat /tmp/opencode/phase-1.2-isolation/daemon-credentials/telegram_bot_token"]`, `save: ["cat *"]`; reply `once` → `204`; tool completed with `exit: 1`, output `cat: ... No such file or directory`; fake token marker absent | PASS |
| `execute` deny end-to-end (baseline) | No Code Mode execution; no prompt | 0 permission events; `execute` absent from the model's advertised tool list (29 tools, no `execute`); forced `execute` call failed with `{"type":"tool.execution","message":"No tool named \"execute\" is currently available. Please use a tool from the available tool list."}`; no Code Mode execution | PASS |
| `opencode_api` deny (scratch session with only `execute` allowed) | `fetch("opencode:///api/info")` rejected by `opencode_api` deny | Temporary session-level `permissions: [{"action":"execute","resource":"*","effect":"allow"}]` on top of unchanged baseline; `execute` then advertised; returned content `FETCH_DENIED: Permission denied: opencode_api`; metadata `toolCalls: [{tool: "fetch", status: "error", url: "opencode:///api/info"}]`; 0 permission events; no `UNEXPECTED_OK` | PASS |
| `edit` ask before file change | `permission.asked` action `edit`; file unchanged before reply; `once` applies edit | `permission.asked`: `action: "edit"`, `resources: ["note.txt"]`, `save: ["*"]`; file content before reply still `hello isolation`; reply `once` → `204`; afterwards `edited inside sandbox`; tool completed `Edited note.txt (1 replacement)` with modified metadata | PASS |
| Saved permission rules cleanup | No saved rules after `once` replies | `GET /api/permission/saved?location[directory]=/mnt/test-app` → `{"data":[]}` | PASS |

All 15 live checks passed. The run also confirmed the `external_directory` caveat from the API
spike: `shell cat` of an outside-project path does not trigger an `external_directory` permission
request and is governed by the `shell` rule; even after approval, the bubblewrap/OS boundary prevented
reading the hidden daemon credential.

### Unverified or out of scope in this run

- Real OS users `ghostlink`/`agent`, filesystem ACLs, systemd units, and `LoadCredential=` delivery
  are **UNVERIFIED** on the target host; Gate G1 remains open (see section 4).
- Real Telegram bot and real LLM provider credentials were not used (mock provider only); Telegram
  and provider traffic were not tested.
- Target-host worktree/snapshot rollback was not executed on the target host; the procedure is
  documented in [`docs/isolation.md`](../isolation.md).
- `opencode_api` was verified for the `opencode:///api/info` GET route with baseline deny; other
  curated routes/methods were covered by the Phase 0.2 spike, not re-run here.
- `*.env.*` was exercised with `.env.local`; other suffix variants were not separately exercised.

## 3. Verified vs pending

### Verified in the bubblewrap development sandbox (2026-12-29)

- `./scripts/isolation-check.sh` 9/9 checked mount/user-namespace properties (allowed project
  read/write, synthetic agent home, hidden host homes, hidden host `/tmp`/scratch, hidden sibling
  project and fake daemon credentials, read-only `/etc` and `/usr`).
- OpenCode 2.7.0 starts inside bubblewrap with no `--auto`, binds loopback only, authenticates with
  Basic auth, and returns JSON `/api/info` version `2.7.0`.
- `GET /api/agent?location[directory]=...` shows the baseline permission block appended to `build`
  and implements last-match-wins for all baseline actions after the location is initialized.
- Real tool calls: shell ask/`once` with full command and save pattern; `git status` allow; `git push`
  deny; `.env` and `.env.local` read deny; normal README read allow; `external_directory` deny;
  approved shell reading a hidden host daemon credential fails inside the sandbox; `edit` ask/`once`;
  `execute` deny end-to-end (tool not advertised, forced call rejected); `opencode_api` deny
  (`Permission denied: opencode_api`) in a scratch session with only `execute` allowed; no saved
  permission rules left behind.
- `systemd-analyze verify deploy/systemd/opencode.service` passes with exit 0;
  `systemd-analyze verify deploy/systemd/ghost-linkd.service` reports only the expected
  missing-binary warning because `/usr/local/bin/ghost-linkd` is not installed on this development
  host (syntax parses; combined exit 1 solely for that warning). The OpenCode `ExecStart` shell
  snippet was separately exercised: it exports `OPENCODE_PASSWORD` from
  `$CREDENTIALS_DIRECTORY/opencode_password` and exits non-zero when the credential file is missing.

### Pending on the target host — Gate G1 remains open

The following require root or passwordless sudo and real host provisioning; this development host
has neither. See [`docs/isolation.md`](../isolation.md) for exact commands and acceptance criteria.

- Create real OS users/groups `ghostlink` and `agent`; verify distinct UID/GID, no shared
  supplementary groups, and processes running under separate users.
- Install and verify ownership/modes/ACLs for `/etc/ghostlink`, `/etc/ghostlink/credentials`,
  `/var/lib/ghostlink`, `/etc/opencode`, `/etc/opencode/credentials`, `/var/lib/opencode`, allowed
  projects, owner home/`~/.ssh`, and non-allowed projects.
- Prove with `sudo -u agent` open-without-reading tests that the agent cannot open the bot token,
  OpenCode credential sources, daemon database/config, owner home/`~/.ssh`, or other projects, while
  it can read only the allowed project.
- Install `ghost-linkd.service` and `opencode.service`, verify with `systemd-analyze verify`, start
  them with real `LoadCredential=` files, and confirm users, hardening masks, and credential delivery.
- Repeat effective `/api/agent` and real tool-call checks on the target host with the deployed
  configuration, including no `--auto` and no stale saved permission rules.
- Record target-host `isolation-check` evidence, worktree/snapshot rollback, and review before
  closing Gate G1. Bubblewrap dev evidence cannot close Gate G1 by itself.

## 4. Limitations and boundary

- Bubblewrap maps the invoking host UID to UID 65534 inside a user namespace on the **same host
  kernel**; it is mount/user-namespace isolation, not separate real OS accounts, ACLs, or systemd
  units. Production isolation still depends on the `ghostlink`/`agent` users, file permissions/ACLs,
  and installed systemd units described in [`docs/isolation.md`](../isolation.md).
- The live sandbox used `--ro-bind / /` and hid `/home`, `/root`, `/tmp`, `/var`, `/opt`, and `/srv`;
  read-only host system directories remain visible in this development setup. On the target host,
  OS users/ACLs are the boundary for all remaining host paths.
- `/api/agent` is location-scoped and lazy: before a location was warmed up, querying `/api/agent`
  without the encoded `location[directory]` parameter returned an empty list or preregistration
  rules; after opening a session in the test location, the query showed the appended baseline. The
  target-host verification procedure in [`docs/isolation.md`](../isolation.md) accounts for this.
- Under baseline `execute: deny`, OpenCode removed the `execute` tool from the advertised tool list
  rather than emitting a literal `Code Mode is disabled` message during a normal call; the forced
  call returned `No tool named "execute" is currently available...`. This is the end-to-end baseline
  deny behavior on 2.7.0.
- Raw logs, mock transcripts, and the scratch harness stay under `/tmp/opencode/phase-1.2-isolation/`
  and are intentionally not committed; only sanitized evidence is recorded here.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and target-host
  verification procedure.
- [Security model](../security.md) — invariants, threat controls, and OpenCode permission baseline.
- [Secrets and credentials](../secrets.md) — credential layout, delivery, rotation, and leak response.
- [`deploy/opencode/opencode.json`](../../deploy/opencode/opencode.json) — production OpenCode
  permission baseline.
- [`deploy/systemd/`](../../deploy/systemd) — `ghost-linkd.service` and `opencode.service` templates.
- [`scripts/isolation-check.sh`](../../scripts/isolation-check.sh) — root-free bubblewrap smoke test.
- [OpenCode 2.7.0 API spike](../spikes/2026-12-29-opencode-v2.7.0-api/README.md) — Phase 0.2 API and
  permission findings.
