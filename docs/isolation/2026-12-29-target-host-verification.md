# Target-host Gate G1 isolation verification (Phase 1.2)

- **Date:** 2026-12-29
- **Status:** target-host verification complete; **Gate G1 isolation is closed**. **Phase 1.3 live
  bot run passed (2026-12-29)** with a real test bot token and a mock OpenCode provider; production
  must still replace the mock provider and test credentials and decide whether to enable the units.
- **Environment:** Linux x86_64 target host with systemd; OpenCode v2.7.0 installed at
  `/usr/local/bin/opencode`; `ghost-linkd` built from a main snapshot available at verification
  time (pre-2.3b; no live Telegram/OpenCode integration was required for the isolation run); local
  mock LLM provider.
- **Scope:** real OS users, filesystem permissions/ACLs, installed systemd units, OpenCode
  authentication and effective permission baseline, live tool calls, OS isolation read tests,
  `LoadCredential=` delivery for `ghostlink`, worktree rollback, and cleanup; plus the Phase 1.3
  live Telegram run with a test bot token and mock OpenCode provider.
- **Credentials/privacy:** the Gate G1 isolation run used test-only generated placeholder
  credentials; no real Telegram bot token, real LLM keys, outbound Telegram/LLM calls, or real
  projects were used there. The later Phase 1.3 live run used a real test bot token with outbound
  Telegram calls and a test-only mock OpenCode provider (no real LLM keys or real projects). Raw
  logs remain outside the repository; only sanitized evidence is recorded here. No credential
  values, password, Basic auth header, real usernames, personal home paths, or numeric allowlist IDs
  are included.

## Provisioned state

| Item | Provisioned state |
| --- | --- |
| OS users | `ghostlink` (UID/GID 955:955), `agent` (UID/GID 956:956); dedicated system users with separate groups |
| Binaries | `/usr/local/bin/opencode` v2.7.0 and `/usr/local/bin/ghost-linkd`, `root:root`, mode `0755` |
| Daemon paths | `/etc/ghostlink` `root:ghostlink` `0750`; `/etc/ghostlink/credentials` `root:root` `0700`; credential files `root:root` `0600`; `/var/lib/ghostlink` `ghostlink:ghostlink` `0700` |
| OpenCode paths | `/etc/opencode` `root:root` `0755`; `/etc/opencode/opencode.json` `root:root` `0644`; `/etc/opencode/credentials` `root:root` `0700`; `/etc/opencode/credentials/opencode_password` `root:root` `0600`; `/var/lib/opencode` `agent:agent` `0700` |
| Units | `deploy/systemd/ghost-linkd.service` and fixed `deploy/systemd/opencode.service` installed under `/etc/systemd/system/`; **disabled at boot** (inactive after Gate G1 testing; manually active during the Phase 1.3 live run) |
| Synthetic project | `/srv/ghostlink/projects/test-app` owned by the human owner with ACL `u:agent:rwX` plus default ACL; `ghostlink` traversal (`--x`); harmless fake `.env` and `.env.local` markers |
| Test config | `/etc/opencode/opencode.json` contains the 10-rule permission baseline merged with a **test-only mock provider**; root-only credential files (`telegram_bot_token` holds the test bot token and `opencode_password` the test OpenCode password after the Phase 1.3 live run) |

The units are installed but **not enabled at boot**. At the time of the Gate G1 isolation run no
live daemon/Telegram flow was tested; the later Phase 1.3 live run is recorded below. The mock
provider configuration and test credentials are verification-only and must be replaced before
production use.

## Template defect and fix

The original `deploy/systemd/opencode.service` set:

```ini
Environment=XDG_CONFIG_HOME=/etc/opencode
```

Under `ProtectSystem=full`, `/etc` is read-only. OpenCode 2.7.0 appends `/opencode` to
`XDG_CONFIG_HOME`, so it resolved the configuration directory as `/etc/opencode/opencode` and tried
to create it. Service startup failed with:

```text
EROFS: read-only file system, mkdir '/etc/opencode/opencode'
```

The fix keeps `/etc` read-only while pointing OpenCode at the existing `/etc/opencode` directory:

```diff
-Environment=XDG_CONFIG_HOME=/etc/opencode
+Environment=XDG_CONFIG_HOME=/etc
```

With `XDG_CONFIG_HOME=/etc`, OpenCode resolves `$XDG_CONFIG_HOME/opencode` to `/etc/opencode` and
reads `/etc/opencode/opencode.json`. The surrounding unit comment was updated to document this. The
fixed unit was installed on the target host and re-verified **without a drop-in**; all 20/20
systemd/runtime checks passed.

## Results

### Users and groups

| Check | Expected | Observed | Status |
| --- | --- | --- | --- |
| Service users exist | Separate `ghostlink` and `agent` system users | `ghostlink` 955:955, `agent` 956:956; distinct UID/GID | PASS |
| No shared supplementary groups | `agent` not in `ghostlink` or unrelated groups | `agent` has no shared group membership | PASS |
| Unit identities | Units run as their own users | `opencode.service` → `agent:agent`; `ghost-linkd.service` → `ghostlink:ghostlink` | PASS |

### Ownership and modes

| Path | Observed | Status |
| --- | --- | --- |
| `/etc/ghostlink` | `root:ghostlink` `0750` | PASS |
| `/etc/ghostlink/ghost-link.toml` | `root:ghostlink` `0640` | PASS |
| `/etc/ghostlink/credentials` and token/password sources | `root:root` `0700` / `0600` | PASS |
| `/var/lib/ghostlink` | `ghostlink:ghostlink` `0700` | PASS |
| `/etc/opencode` and `opencode.json` | `root:root` `0755` / `0644` | PASS |
| `/etc/opencode/credentials` and password source | `root:root` `0700` / `0600` | PASS |
| `/var/lib/opencode` | `agent:agent` `0700` | PASS |
| Synthetic project ACL | Owner `owner:owner`; `agent` `rwX` with default ACL; `ghostlink` traversal `--x` | PASS |

### Systemd and unit runtime

| Check | Expected | Observed | Status |
| --- | --- | --- | --- |
| Fixed `opencode.service` without drop-in | Service starts and reads `/etc/opencode/opencode.json` under read-only `/etc` | 20/20 systemd/runtime checks passed; no `EROFS`; no drop-in used | PASS |
| Hardening and masks | Dedicated user, `ProtectSystem=full`, `InaccessiblePaths=/etc/ghostlink /var/lib/ghostlink`, no `--auto` | Unit ran as `agent` with hardening directives and daemon path masks; daemon config/state inaccessible | PASS |
| `LoadCredential=` delivery for `ghostlink` | Transient unit receives both credentials read-only under `$CREDENTIALS_DIRECTORY` without log leakage | Transient unit printed `CREDENTIALS_OK`; test token length 36 bytes and test password length 65 bytes exposed as expected | PASS |
| End-of-run unit state | Units left disabled/inactive | Both units installed, disabled and inactive; test processes stopped | PASS |

### OpenCode authentication and effective policy

| Check | Expected | Observed | Status |
| --- | --- | --- | --- |
| `/api/info` unauthenticated | HTTP 401 | `401` without credentials | PASS |
| `/api/info` authenticated | HTTP 200 JSON with version `2.7.0` | JSON response `version: "2.7.0"` | PASS |
| `/api/agent` effective baseline | 10 baseline rules appended after built-in rules, last match wins | 10 baseline rules appended; 27 rules total for `build` | PASS |
| Effective rule checks | `.env`/`.env.*` deny; edit/shell ask; `git status` allow; `git push` deny; `external_directory`/`execute`/`opencode_api` deny | All effective decisions matched the baseline | PASS |

### Live tool calls

16/16 live tool-call checks passed against OpenCode 2.7.0 with the deployed configuration:

| Scenario | Observed | Status |
| --- | --- | --- |
| Harmless `shell` command | `permission.asked` action `shell` with full command; `once` executed the command as `agent` | PASS |
| Project `.env` and `.env.local` reads | Denied by `read` baseline rules; no content returned | PASS |
| Outside-project read (`external_directory`) | Denied; no content returned | PASS |
| `execute` (Code Mode) | Denied end-to-end; no prompt/execution | PASS |
| `opencode_api` | Denied with `Permission denied: opencode_api` in a throwaway session that allowed `execute` | PASS |
| `edit` in project | `permission.asked`; file unchanged before reply; `once` applied the edit | PASS |
| `shell git status` | Allowed without prompt | PASS |
| `shell git push` | Denied without prompt; no push attempted | PASS |
| Saved permission rules | No saved rules remained after testing | PASS |

### OS isolation read tests

42/42 target-host OS isolation checks passed. Open-without-reading tests confirmed:

| Principal and check | Observed | Status |
| --- | --- | --- |
| `agent` reads protected daemon/OpenCode files | Open failed for Telegram token, password sources, `ghostlink` config, `/var/lib/ghostlink` state/database, and `/etc/opencode/credentials` | PASS |
| `agent` reads owner data and other projects | Open failed for owner home/`~/.ssh` and non-allowed projects | PASS |
| `agent` accesses allowed project | Read and write worked only for `/srv/ghostlink/projects/test-app` | PASS |
| `ghostlink` reads secrets or agent state | Open failed for Telegram token/password sources and `/var/lib/opencode` agent state | PASS |

### Rollback and cleanup

| Check | Observed | Status |
| --- | --- | --- |
| Worktree rollback | Separate git worktree created and removed; test repository restored/clean; ownership drift on `.git/index` restored | PASS |
| Cleanup | 27/27 cleanup checks passed; test files removed; test processes stopped | PASS |
| Ports | `127.0.0.1:4096` and `127.0.0.1:14099` closed after testing | PASS |
| Unrelated user service | Pre-existing unrelated user service on port `49374` remained untouched | PASS |

## Findings and notes

- **`safe.directory` for projects owned by the human owner:** projects owned by the human owner but
  granted to `agent` via ACL need a scoped git `safe.directory` entry in
  `/var/lib/opencode/.gitconfig`, for example:
  `[safe] directory = /srv/ghostlink/projects/test-app` (or
  `git config --file /var/lib/opencode/.gitconfig --add safe.directory /srv/ghostlink/projects/test-app`
  run as `agent`). Without it, `git status` fails with dubious ownership even though the ACL grants
  access. Scope entries to trusted projects only; never use `*`.
- **Ownership drift from agent git operations:** git operations run by `agent` can rewrite
  `.git/index` (and potentially other repository files) as `agent:agent` instead of the human owner.
  Cleanup restored the owner. Restore or coordinate ownership for affected files after testing; do
  not blindly run `chown -R` on a project.
- **`.env`/`.env.*` OS-readable caveat:** files inside an allowed project are readable by `agent` at
  the OS ACL level, including `.env` and `.env.*`. OS isolation does not hide allowed project files
  from the agent; the OpenCode `read *.env` / `read *.env.*` deny rules are the only guard for them.
  Keep secrets that must be hidden from the agent outside allowed projects.
- **Mock provider is test-only:** `/etc/opencode/opencode.json` contains a test-only mock provider
  configuration used for local verification. Replace it with a real trusted provider (preserving the
  10-rule baseline unchanged) before production use.
- **Test credentials and disabled units:** the test bot token and OpenCode password remain
  root-only, and both units are **disabled at boot** (manually active during the Phase 1.3 live run).
  The mock provider and test credentials must be replaced with production values and unit enablement
  decided separately; see [Live Telegram run](#live-telegram-run-phase-13-2026-12-29).

## Live Telegram run (Phase 1.3, 2026-12-29)

After Gate G1 closed, the Phase 1.3 live bot path was exercised on the target host with a real test
bot token and a mock OpenCode provider. No credential values or numeric allowlist IDs are recorded.

- **Credentials and allowlist:** the root-only `/etc/ghostlink/credentials/telegram_bot_token`
  (`root:root` `0600`) holds the test bot token; the owner's numeric Telegram user ID allowlist is set
  in `/etc/ghostlink/ghost-link.toml`. The token was delivered to the daemon via `LoadCredential=`.
- **Binaries and units:** `ghost-linkd` was rebuilt from main `a7d4073` (Phase 2.3b) and installed;
  the fixed `opencode.service` and `ghost-linkd.service` were manually started and are **disabled at
  boot**.
- **Backends:** mock OpenCode provider `mockmock/mock-model` with a static test reply on
  `127.0.0.1:14099`; OpenCode `2.7.0` on `127.0.0.1:4096`; the pre-existing unrelated OpenCode
  service on port `49374` was left untouched.
- **Real Telegram exchange (owner screenshot):**
  - `/start` → `GhostLink is running. Use /help to see available commands.`
  - `/new` → `New OpenCode session created.`
  - `/status` → `GhostLink is running.` / `OpenCode: connected (version 2.7.0)` / `Active run: none`
  - plain text `Привет.` → final reply `MOCK_LIVE_REPLY: mock provider online on target host`
- **Service and state checks:** service logs confirmed Telegram accepted the token (`deleteWebhook`
  and `setMyCommands`), both loops started, and the OpenCode event stream connected; `ghost-linkd`
  was active with `NRestarts=0`. The state database `/var/lib/ghostlink/ghost-link.db` was created
  with the expected `ghostlink` ownership/modes; SQLite showed inbox and run rows in `done` state and
  no active run.
- **Caveats:** the mock provider and test credentials are verification-only and must be replaced
  before production; the units remain disabled at boot (enabling is a separate decision); secrets
  are not recorded in this report or repository.

## Gate status

**Gate G1 (isolation) is closed on the target host (2026-12-29).** The checks above prove the
isolation boundary with real OS users/ACLs and the installed systemd unit: `agent` cannot read the bot
token, daemon credentials/state/config, owner home/`~/.ssh`, or non-allowed projects, while the
allowed project works; effective permissions and live tool calls match the baseline; rollback and
cleanup succeeded.

**Phase 1.3 live bot run passed on the target host (2026-12-29)** with a real test bot token and a
mock OpenCode provider; see [Live Telegram run](#live-telegram-run-phase-13-2026-12-29). Phase 1 is
complete. Production readiness still requires replacing the test-only mock provider in
`/etc/opencode/opencode.json` with a real trusted provider (preserving the 10-rule baseline), deciding
whether to keep or rotate the test token/credentials, and deciding whether to enable the units
(disabled at boot). These are production caveats and do not reopen Gate G1 or Phase 1.3.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and repeat verification
  procedure.
- [Bubblewrap sandbox verification](2026-12-29-bubblewrap-sandbox.md) — Phase 1.2 development sandbox
  evidence (superseded for target-host Gate G1 by this report).
- [Security model](../security.md) — invariants, threat controls, and OpenCode permission baseline.
- [Secrets and credentials](../secrets.md) — credential layout, delivery, rotation, and leak
  response.
- [Roadmap](../roadmap.md) — Phase 1, Gate G1, and Phase 1.3 status.
- [`deploy/systemd/opencode.service`](../../deploy/systemd/opencode.service) — fixed OpenCode unit
  template.
