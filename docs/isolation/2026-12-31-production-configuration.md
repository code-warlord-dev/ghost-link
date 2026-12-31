# Production configuration applied (2026-12-31)

- **Date:** 2026-12-31
- **Status:** production configuration decisions applied on the target host (Issue #74):
  `/etc/opencode/opencode.json` now uses the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule permission
  baseline from [`deploy/opencode/opencode.json`](../../deploy/opencode/opencode.json) unchanged;
  the owner's active OpenCode Go OAuth credential was imported into the isolated `agent` OpenCode
  data store; the current bot token was kept without rotation; hybrid systemd enablement keeps
  `opencode.service` enabled and active at boot while `ghost-linkd.service` stays disabled and
  inactive for manual handoff starts; the owner's local Telegram TUI bridge remains active and owns
  the bot by default; and all trusted project directories were configured with ACLs and scoped git
  `safe.directory` entries (8 trusted projects total, including the existing test project). The
  subsequent final production validation completed on 2026-12-31 with the deployed binary from main
  `53d9304`, the real OpenCode Go provider, and the local bridge handoff, including the `/variant`
  flow and a real prompt/permission flow; startup validation required switching the installed
  `ghost-linkd.service` to `ProtectHome=read-only` (backup
  `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`). After cleanup
  `opencode.service` is enabled and active, `ghost-linkd.service` is disabled and inactive, and the
  local bridge is active. Issue #80 then added `SuccessExitStatus=143` to the repository
  `opencode.service` template, and the target host's installed unit was updated and verified on
  2026-12-31 (Issue #82; root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`: `systemd-analyze verify` passed,
  stop `inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`, start
  `active`/`Result=success`+`enabled`, health HTTP 401), closing the Issue #80 follow-ups; the
  `systemd-inhibit` honest-denial policy is accepted, hybrid manual `ghost-linkd` is kept, and
  at that step Issue #33 (image attachments, daemon and local TUI bridge) was the next priority;
  no full production-readiness claim is made. See the
  [final production validation report](2026-12-31-production-validation.md).
  **Follow-up (later on 2026-12-31):** Issue #33 image attachments were completed and
  live-verified. The host was updated to main `4b5f4a1` (SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; root-only backups
  `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
  `/var/backups/ghostlink-4/ghost-link.db.pre-v9`) with SQLite migrated from schema v8 to v9
  preserving rows; the owner's local TUI bridge was updated for images both directions and the
  GhostLink bot passed a real OpenCode Go photo prompt through the outbox plus a permission Once
  flow, with metadata-only SQLite and no base64/data URLs in the journal. Final state remains
  `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive (hybrid manual), local
  bridge active, now with schema v9. See the
  [image attachments live report](2026-12-31-image-attachments-live.md).
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); OpenCode 2.7.0 listening only on loopback `127.0.0.1:4096`; separate
  systemd units `opencode.service` and `ghost-linkd.service` (unit hardening unchanged at this
  configuration step; the later final validation switched `ghost-linkd.service` to
  `ProtectHome=read-only`); owner's local Telegram TUI bridge active as the default bot-token
  poller; the pre-existing unrelated OpenCode instance on loopback port `49374` was left untouched.
- **Scope:** provider/model configuration, provider credential import, provider prompt probe,
  bot-token decision, systemd enablement decision, trusted project configuration and ACLs,
  configuration validation, backups, and documentation. No runtime code, systemd unit files,
  scripts, services beyond the enablement decision, or host hardening were changed in this
  configuration step; the later final validation is recorded below and in the
  [final production validation report](2026-12-31-production-validation.md).
- **Credentials/privacy:** no token, OAuth value, password, Basic auth header, allowlist/user ID,
  owner chat ID, username, hostname, personal path, project name/path, session ID, or private
  message content is recorded. Raw logs and temporary root-only backups remain outside the
  repository. The only quoted probe string is the synthetic marker `GHOSTLINK_PROBE_OK`.

## Provider and permission baseline

- `/etc/opencode/opencode.json` now selects the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash`; there is no custom `providers` block and no mock provider
  block remains.
- The `permissions` array is exactly the 10-rule baseline from
  [`deploy/opencode/opencode.json`](../../deploy/opencode/opencode.json) unchanged: `read *`
  allow with `*.env`/`*.env.*` deny, `edit *` and `shell *` ask, `shell git status *` allow,
  `shell git push *` deny, and `external_directory`, `opencode_api`, and `execute` deny. No
  `--auto` and no permission relaxation.
- Root-only config backups made before the changes:
  `/var/backups/ghostlink-4/opencode.json.pre-opencode-free` and
  `/var/backups/ghostlink-4/opencode.json.pre-go-model`. Backup directory stays `0700` and files
  stay root-only; contents are never attached to issues or chat.

## OpenCode Go credential import

- The owner's active `opencode` integration OAuth credential was exported locally from the
  owner's OpenCode profile and staged only briefly as a root-only temporary file.
- It was imported into the isolated `agent` OpenCode data store with
  `opencode auth import --standalone`. The `--standalone` flag is required during import: without
  it the CLI tries to bind the unrelated port `49374`; standalone mode avoids touching it.
- The credential now lives in the agent-owned OpenCode database
  `/var/lib/opencode/data/opencode/opencode.db` (mode `0600` under `/var/lib/opencode` mode
  `0700`). `opencode auth list --standalone` run as `agent` shows `OpenCode Default stored`.
- The root-only temporary export was deleted after import; no secret value was logged, printed,
  committed, or otherwise persisted. An earlier free-tier `opencode/*-free` attempt returned
  `provider.free-limit` because the OpenCode credential was missing, which is why the OpenCode Go
  credential was imported.
- Security nuance: unlike root-only `LoadCredential=` secrets, this provider OAuth token is
  necessarily readable by the `agent` OpenCode process/state (`0600` agent-owned); other OS users
  cannot read it. See [Secrets](../secrets.md#opencode-go-provider-credential-agent-owned) for the
  storage and rotation/re-import outline.

## Provider probe and model catalog

- A direct temporary OpenCode session health/auth probe with the real provider succeeded:
  `finish=stop` and the response contained the synthetic `GHOSTLINK_PROBE_OK` marker. The
  temporary session was deleted afterwards (HTTP 204).
- After the credential import, the model catalog listed 42 models, including
  `opencode-go/deepseek-v4.1-flash`.

## Bot token decision

- The current test bot token was kept without rotation. It was not logged, printed, or published.
  The owner's local Telegram TUI bridge continues to use the same token, so only one poller may
  run at a time.

## Hybrid systemd enablement

- `opencode.service` is **enabled at boot** and **active**, serving OpenCode 2.7.0 on
  `127.0.0.1:4096`; the health endpoint responds and loopback-only binding is unchanged.
- `ghost-linkd.service` remains **disabled and inactive** by explicit hybrid decision. It is
  started manually only in a planned window after stopping the local Telegram TUI bridge, because
  a bot token can have only one long-polling owner.
- The owner's local Telegram TUI bridge remains active and owns the bot by default. Starting
  `ghost-linkd` still requires the coordinated bridge handoff; after stopping `ghost-linkd`, the
  bridge is restored active.
- Unit hardening and unit files were unchanged by the configuration step itself; only the
  enablement state of `opencode.service` was applied then.
- Update from the 2026-12-31 final validation: the deployed binary at that step was main `53d9304`
  (historical; later the same day updated to `4b5f4a1`/schema v9; SHA256
  `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backup
  `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`). The installed `ghost-linkd.service` now uses
  `ProtectHome=read-only` instead of `ProtectHome=true`, with no bind lines, because trusted
  project paths under `/home` must be traversable for startup config validation. `/home` remains
  non-writable and OS permissions/ACLs still protect the owner home, SSH files, and non-trusted
  files (`ghostlink` has only `x` traversal on shared project parents/project directories). The
  previous installed unit was backed up root-only at
  `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`. `systemd-analyze verify` and
  `--check-config` as `ghostlink` passed, the service started with 8 projects, and it was cleanly
  stopped after validation with the local bridge restored active.

## Trusted projects and ACLs

- `/etc/ghostlink/ghost-link.toml` was backed up root-only at
  `/var/backups/ghostlink-4/ghost-link.toml.pre-projects-production`.
- All 7 directories from the owner's projects root were added alongside the existing test project:
  **8 trusted projects total**. Project names and paths are intentionally not listed here or in
  other public documents.
- Traversal (`x`) ACLs were added on the shared projects parent directories for both `agent` and
  `ghostlink`. Each trusted project directory received a recursive `u:agent:rwX` ACL plus a
  default ACL for new files, and `u:ghostlink:x` on the project directory for startup validation.
- Scoped git `safe.directory` entries for the configured project paths were added to
  `/var/lib/opencode/.gitconfig` (never wildcard entries).
- `ghost-linkd --config /etc/ghostlink/ghost-link.toml --check-config` passed as `ghostlink`.
- Known behavior: `/api/model` for a newly configured project path can return 0 models until the
  first session or provider warm-up for that project; this is the documented cold-start catalog
  behavior, not a configuration failure.

## Verification summary

| Check | Observed | Status |
| --- | --- | --- |
| Provider config | `/etc/opencode/opencode.json` uses built-in `opencode-go/deepseek-v4.1-flash`; no `providers` block; mock provider removed | PASS |
| Permission baseline | `permissions` is exactly the 10 rules from `deploy/opencode/opencode.json`; no `--auto`, no relaxation | PASS |
| Backups | Root-only `/var/backups/ghostlink-4/opencode.json.pre-opencode-free`, `opencode.json.pre-go-model`, `ghost-link.toml.pre-projects-production` | PASS |
| Provider credential | Imported with `opencode auth import --standalone` into agent-owned `/var/lib/opencode/data/opencode/opencode.db` (`0600` in `0700`); `opencode auth list --standalone` as `agent` shows `OpenCode Default stored`; root-only temp export deleted | PASS |
| Provider probe | Temporary session prompt with real provider returned `finish=stop` and `GHOSTLINK_PROBE_OK`; session deleted (204); catalog listed 42 models including `opencode-go/deepseek-v4.1-flash` | PASS |
| Bot token | Current token kept (no rotation); never logged or published | DECIDED |
| Hybrid enablement | `opencode.service` enabled and active on loopback `4096` (OpenCode 2.7.0 health OK); `ghost-linkd.service` disabled and inactive for manual handoff start; local bridge active and owns the bot by default | PASS |
| Trusted projects | 8 trusted projects configured (7 from owner's projects root + existing test project); traversal/recursive/default ACLs and scoped `safe.directory` entries applied; `--check-config` passed as `ghostlink` | PASS |
| Cold-start behavior | Newly configured project paths may return 0 models from `/api/model` until the first session/warm-up; documented in runbook | KNOWN |
| Deployed artifact (final validation, historical; later updated to `4b5f4a1`/schema v9) | `ghost-linkd` built from main `53d9304` and installed; SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backup `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304` | PASS |
| `ProtectHome` fix | Installed unit switched `ProtectHome=true` -> `ProtectHome=read-only` (no bind lines; all other hardening lines unchanged) after trusted project paths under `/home` failed startup validation; backup `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`; `systemd-analyze verify` and `--check-config` as `ghostlink` passed; service started with 8 projects | PASS |
| Final production validation | Bounded manual window with real OpenCode Go provider, bridge handoff, `/variant` flow, real prompt `GHOSTLINK_REAL_OK`, real permission Once flow, and outbox delivery; cleanup `clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted, outbox 50 rows all done, `quick_check` ok, schema v8 | PASS |
| Final service/bridge state | `opencode.service` enabled and active; `ghost-linkd.service` disabled and inactive; local bridge active; config still OpenCode Go/no mock; 10-rule permission baseline, permissions, and credentials unchanged | PASS |
| Host `opencode.service` stop-exit fix (Issue #82) | Installed unit updated with `SuccessExitStatus=143` (root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`); `systemd-analyze verify` passed; requested stop ended `inactive`/`Result=success`/`ExecMainStatus=143` without `failed`/`reset-failed`; start returned `active`/`Result=success` and remained `enabled`; unauthenticated `127.0.0.1:4096/api/info` returned HTTP 401; all other lines/hardening unchanged | PASS |

## Remaining decisions and follow-ups

- **Final production validation:** completed on 2026-12-31 with the deployed `53d9304` binary and
  the real OpenCode Go provider (historical; host later updated to `4b5f4a1`/schema v9, see the
  follow-up note in Status); see the
  [final production validation report](2026-12-31-production-validation.md). The
  `ProtectHome=read-only` unit fix is recorded above; no bounded validation window remains pending.
- **`opencode.service` stop exit code (resolved later on 2026-12-31, Issue #82):** Issue #80 added
  `SuccessExitStatus=143` to the repository `deploy/systemd/opencode.service` template so a
  requested stop of OpenCode 2.7.0 is treated as clean instead of failed until `reset-failed`; all
  other lines/hardening are unchanged. This report initially recorded the host update as pending;
  the target host's installed unit was then updated and verified the same day: root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`, `systemd-analyze verify` passed,
  `systemctl stop opencode.service` ended `ActiveState=inactive`/`Result=success`/
  `ExecMainStatus=143` without `failed`/`reset-failed`, `systemctl start opencode.service` returned
  `active`/`Result=success` and remained `enabled`, and unauthenticated
  `http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact). Final state:
  `opencode.service` active+enabled, `ghost-linkd.service` inactive+disabled, local bridge active;
  all Issue #80 follow-ups are closed.
- **`systemd-inhibit` policy:** accepted (Issue #80) — keep the honest denial observed in the Gate
  G4 probe and final validation (`exit_code=Some(1)`, no sleep lock, runs unaffected, hardening
  unchanged); no broad polkit exception. An optional future narrow polkit exception would require
  security review and live verification.
- **Hybrid by design:** `ghost-linkd.service` stays disabled and inactive unless a later decision
  changes the single-poller ownership model.
- **Follow-up completed later on 2026-12-31:** Issue #33 (image attachments) was completed/deployed
  on main `4b5f4a1`/schema v9 and live-verified in the GhostLink daemon and the owner's local TUI
  bridge; see the [image attachments live report](2026-12-31-image-attachments-live.md). Optional
  Phase 5 Cloudflare heartbeat remains optional and not implemented; no mandatory image work is
  pending.
- **No full production-readiness claim:** the final real-provider validation step is complete and
  the Issue #80 host unit follow-up is closed, but the remaining follow-ups above stay open.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and repeat checks.
- [Operator runbook](../runbook.md) — current hybrid state, handoff, triage, and credential hygiene.
- [Secrets and credentials](../secrets.md) — credential storage, OpenCode Go import/rotation, and
  leak response.
- [Configuration](../configuration.md) — TOML and systemd operational behavior.
- [Final production validation](2026-12-31-production-validation.md) — deployed `53d9304`,
  `ProtectHome=read-only` fix, real-provider variant/prompt/permission validation, and cleanup
  (historical earlier release; host later updated to `4b5f4a1`/schema v9).
- [Image attachments deploy and live verification](2026-12-31-image-attachments-live.md) — deployed
  `4b5f4a1`/schema v9, local bridge both directions, real-provider bot photo and permission Once,
  metadata-only DB/logs, cleanup, final state, and limits.
- [Gate G4 live smoke](2026-12-31-gate-g4-smoke.md) — interactive smoke, sleep/wake, and honest
  `systemd-inhibit` denial.
- [Live Phase 4 redeploy and Gate G4 technical smoke](2026-12-30-live-redeploy-4.md) — target-host
  redeploy, schema migration, and technical smoke.
- [Roadmap](../roadmap.md) — phase status and remaining follow-ups.
