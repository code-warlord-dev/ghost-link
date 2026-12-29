# Target-host Gate G1 isolation verification (Phase 1.2)

- **Date:** 2026-12-29
- **Status:** target-host verification complete; **Gate G1 isolation is closed**. Phase 1.3 live
  `ghost-linkd.service` start with a real test bot token remains pending.
- **Environment:** Linux x86_64 target host with systemd; OpenCode v2.7.0 installed at
  `/usr/local/bin/opencode`; `ghost-linkd` built from a main snapshot available at verification
  time (pre-2.3b; no live Telegram/OpenCode integration was required for the isolation run); local
  mock LLM provider.
- **Scope:** real OS users, filesystem permissions/ACLs, installed systemd units, OpenCode
  authentication and effective permission baseline, live tool calls, OS isolation read tests,
  `LoadCredential=` delivery for `ghostlink`, worktree rollback, and cleanup.
- **Credentials/privacy:** test-only generated placeholder credentials; no real Telegram bot token,
  real LLM keys, outbound Telegram/LLM calls, or real projects were used. Raw logs remain outside the
  repository; only sanitized evidence is recorded here. No credential values, password, Basic auth
  header, real usernames, or personal home paths are included.

## Provisioned state

| Item | Provisioned state |
| --- | --- |
| OS users | `ghostlink` (UID/GID 955:955), `agent` (UID/GID 956:956); dedicated system users with separate groups |
| Binaries | `/usr/local/bin/opencode` v2.7.0 and `/usr/local/bin/ghost-linkd`, `root:root`, mode `0755` |
| Daemon paths | `/etc/ghostlink` `root:ghostlink` `0750`; `/etc/ghostlink/credentials` `root:root` `0700`; credential files `root:root` `0600`; `/var/lib/ghostlink` `ghostlink:ghostlink` `0700` |
| OpenCode paths | `/etc/opencode` `root:root` `0755`; `/etc/opencode/opencode.json` `root:root` `0644`; `/etc/opencode/credentials` `root:root` `0700`; `/etc/opencode/credentials/opencode_password` `root:root` `0600`; `/var/lib/opencode` `agent:agent` `0700` |
| Units | `deploy/systemd/ghost-linkd.service` and fixed `deploy/systemd/opencode.service` installed under `/etc/systemd/system/`; both **disabled and inactive** after testing |
| Synthetic project | `/srv/ghostlink/projects/test-app` owned by the human owner with ACL `u:agent:rwX` plus default ACL; `ghostlink` traversal (`--x`); harmless fake `.env` and `.env.local` markers |
| Test config | `/etc/opencode/opencode.json` contains the 10-rule permission baseline merged with a **test-only mock provider**; test placeholder/empty root-only credential files (`telegram_bot_token`, `opencode_password`) |

The units are installed but **not enabled** and no live daemon/Telegram flow was tested. The mock
provider configuration and placeholder credentials are verification-only and must be replaced before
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
- **Placeholder credentials and disabled units:** the test placeholder token/passwords remain
  root-only, the Telegram token file is empty/placeholder, and both units are disabled/inactive.
  Real credentials and live start belong to Phase 1.3.

## Gate status

**Gate G1 (isolation) is closed on the target host (2026-12-29).** The checks above prove the
isolation boundary with real OS users/ACLs and the installed systemd unit: `agent` cannot read the bot
token, daemon credentials/state/config, owner home/`~/.ssh`, or non-allowed projects, while the
allowed project works; effective permissions and live tool calls match the baseline; rollback and
cleanup succeeded.

**Phase 1.3 is still pending** (do not treat live daemon/Telegram as verified):

- Replace the root-only placeholder `/etc/ghostlink/credentials/telegram_bot_token` with a real test
  bot token (file is currently empty/placeholder).
- Set the owner's real numeric Telegram user ID allowlist in `/etc/ghostlink/ghost-link.toml`.
- Replace the test-only mock provider in `/etc/opencode/opencode.json` with a real trusted provider
  configuration while preserving the 10-rule baseline.
- Rebuild/install the current `ghost-linkd`, start `ghost-linkd.service` and `opencode.service`, and
  verify the real Telegram flow, `LoadCredential=`, and live isolation.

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
