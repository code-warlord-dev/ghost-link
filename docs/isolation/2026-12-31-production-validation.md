# Final production validation (2026-12-31)

- **Date:** 2026-12-31
- **Status:** final production validation completed on the target host with the deployed binary from
  main `53d9304` (Issue #76 model variant feature) and the real OpenCode Go provider. Startup
  validation exposed a `ProtectHome` interaction for trusted projects under `/home`;
  `ProtectHome=read-only` fixed it without relaxing the rest of the unit hardening. Interactive
  `/variant`, real-provider prompt, and permission flows passed; `ghost-linkd` was cleanly stopped
  afterwards and the local Telegram TUI bridge was restored active. This is not a full
  production-readiness claim; remaining follow-ups are listed below. **Follow-up (later on
  2026-12-31):** the host was updated to main `4b5f4a1` (Issue #33 image attachments; SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) with SQLite schema v9
  migrated from v8 preserving rows, and images were live-verified in the owner's local TUI bridge
  and GhostLink bot; see the
  [image attachments live report](2026-12-31-image-attachments-live.md). The results below remain
  the historical record of the earlier `53d9304`/schema v8 validation window.
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); `opencode.service` **enabled and active** with OpenCode 2.7.0 on loopback
  `127.0.0.1:4096`, the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash`, 42 models including `opencode-go/*`, 8 trusted projects, ACLs,
  and the unchanged 10-rule permission baseline; `ghost-linkd.service` **disabled and inactive**
  after cleanup under the hybrid configuration; owner's local Telegram TUI bridge active and
  owning the bot by default; the pre-existing unrelated OpenCode instance on loopback port `49374`
  was left untouched.
- **Deployed artifact:** release `ghost-linkd` built from main `53d9304` (Issue #76) and installed
  to `/usr/local/bin/ghost-linkd`, SHA256
  `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backed up
  root-only at `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`.
- **Scope:** build and install the `53d9304` binary, diagnose and fix the `ghost-linkd` startup
  validation failure for trusted project paths under `/home`, sync the repo unit template, run a
  bounded manual GhostLink window with the real OpenCode Go provider and exclusive bridge handoff
  (context, model variant, real prompt, real permission flow, `systemd-inhibit` observation), and
  clean up. No Rust code, scripts, credentials, permission rules, or host configuration other than
  the installed unit described below were changed.
- **Credentials/privacy:** no token, OAuth value, password, Basic auth header, allowlist/user ID,
  owner chat ID, username, hostname, personal path, project name/path, session ID, or private
  message content is recorded. The project list stays generic (8 trusted projects). The only
  message-like strings quoted are synthetic smoke strings: `GHOSTLINK_REAL_OK`,
  `printf 'ghostlink-real-permission-ok\n'`, `ghostlink-real-permission-ok`, and the synthetic
  variant names exercised through the commands. Raw logs and root-only backups remain outside the
  repository.

## ProtectHome finding and fix

- The previously installed `ghost-linkd.service` used `ProtectHome=true`. On startup,
  configuration validation failed for trusted project paths under `/home` with
  `project <name> path must be an existing directory` because `ProtectHome=true` hides `/home`
  behind an inaccessible tmpfs.
- Attempting `BindReadOnlyPaths` for the shared projects root under `/home` (and its parent) did
  not help because `/home` is still replaced by the inaccessible tmpfs under `ProtectHome=true`.
- The installed unit was switched to `ProtectHome=read-only` and the bind lines were removed; all
  other hardening lines were kept unchanged. `/home` remains non-writable. OS permissions and ACLs
  still protect the owner home, SSH files, and non-trusted files: `ghostlink` has only traversal
  (`x`) ACL on the shared projects parents/project directories and no read access on their
  contents.
- The previous installed unit was backed up root-only at
  `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`.
- `systemd-analyze verify` passed; `ghost-linkd --config /etc/ghostlink/ghost-link.toml
  --check-config` as `ghostlink` passed; the service started successfully with 8 trusted projects.
- The repository template [`deploy/systemd/ghost-linkd.service`](../../deploy/systemd/ghost-linkd.service)
  is synced to `ProtectHome=read-only` with a comment explaining the read-only traversal
  requirement; after this change the installed unit matches the repository template.

## Window setup

- The owner's local Telegram TUI bridge was stopped for exclusive bot polling during the manual
  window and restored active afterwards.
- `ghost-linkd.service` remained disabled per hybrid mode, was started manually during the window,
  and was cleanly stopped after validation. `opencode.service` stayed enabled and active
  throughout.
- The configuration stayed on the real OpenCode Go provider (`opencode-go/deepseek-v4.1-flash`,
  no mock), with 8 trusted projects and the 10-rule permission baseline unchanged.

## Interactive validation

| Area | Observed | Status |
| --- | --- | --- |
| `/help` | Listed `/variant <name>` | PASS |
| `/projects` | Listed 8 trusted projects (names not recorded) | PASS |
| Project/session | Selected a real trusted project and created a new session in it | PASS |
| `/models` | Returned 42 models including `opencode-go/deepseek-v4.1-flash` | PASS |
| Variant set | `/variant max` succeeded; `/status` showed `opencode-go/deepseek-v4.1-flash#max` | PASS |
| Unknown variant | `/variant turbo` was refused with the bounded list `high, low, max (use 'default' to reset).` | PASS |
| Variant reset | `/variant default` reset the variant; `/status` showed `#default` | PASS |
| Model with variant | `/model opencode-go/deepseek-v4.1-flash#high` succeeded; `/status` showed `#high` | PASS |
| Real provider prompt | Synthetic prompt asked for the exact reply `GHOSTLINK_REAL_OK`; the final answer `GHOSTLINK_REAL_OK` was delivered through the durable outbox (`attempts=1`); logs show the prompt accepted and the final answer enqueued/delivered via the outbox | PASS |
| Real permission flow | Synthetic prompt asked to execute only `printf 'ghostlink-real-permission-ok\n'`; the permission card showed action `shell`, the full command, Always rule `shell printf *`, and Once/Always/Deny buttons; pressing Once logged `decision="once" context="permission once callback"`, the tool executed and produced `ghostlink-real-permission-ok`, and the final answer was delivered via the outbox (`attempts=1`) | PASS |
| `systemd-inhibit` | Still honestly denied under the hardened unit (`exit_code=Some(1)`, no sleep lock held); runs continued and hardening was not weakened | PASS (honest denial) |

## Cleanup and final state

| Check | Observed | Status |
| --- | --- | --- |
| Graceful stop / lifecycle | Clean stop completed with `runtime_state.clean_shutdown=1`; active runs 0; runs 12 `done` + 10 `aborted`; outbox 50 rows all `done`; `queued_prompts` 0 | PASS |
| Database integrity | `PRAGMA quick_check=ok`; schema v8 | PASS |
| Target units | `opencode.service` enabled and active; `ghost-linkd.service` disabled and inactive | PASS |
| Local bridge | Restored active after the window | PASS |
| Unit template sync | Installed `ghost-linkd.service` matches the repository template after this PR (`ProtectHome=read-only`) | PASS |
| Configuration / permissions | Still OpenCode Go with no mock; 10-rule permission baseline unchanged; permissions and credentials unchanged | PASS |

## Remaining follow-ups and limits

- **`opencode.service` stop exit code (resolved later on 2026-12-31, Issue #82):** `systemctl stop
  opencode.service` returned exit 143 and left the unit failed until `reset-failed`. Issue #80
  added `SuccessExitStatus=143` to the repository `deploy/systemd/opencode.service` template (all
  other lines/hardening unchanged). This report initially recorded the host application as
  pending; it was completed and verified later the same day: root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`, `systemd-analyze verify` passed,
  `systemctl stop opencode.service` ended `ActiveState=inactive`/`Result=success`/
  `ExecMainStatus=143` without `failed`/`reset-failed`, `systemctl start opencode.service` returned
  `active`/`Result=success` and remained `enabled`, and unauthenticated
  `http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact). Final state:
  `opencode.service` active+enabled, `ghost-linkd.service` inactive+disabled, local bridge active;
  the Issue #80 follow-ups are closed.
- **`systemd-inhibit` policy:** accepted as honest denial (Issue #80) — keep the observed outcome
  under the hardened service user (`exit_code=Some(1)`, no sleep lock, runs unaffected, unit
  hardening unchanged), with no broad polkit exception. An optional future narrow polkit exception
  would require security review and live verification.
- **Hybrid by design:** `ghost-linkd.service` remains disabled/inactive for manual handoff starts;
  the local Telegram TUI bridge owns the bot by default.
- **Next priority (completed later on 2026-12-31):** Issue #33 (image attachments) was completed
  and live-verified on deployed `4b5f4a1`/schema v9 in the GhostLink daemon and the owner's local
  TUI bridge with the real OpenCode Go provider; see the
  [image attachments live report](2026-12-31-image-attachments-live.md). The optional Phase 5
  Cloudflare heartbeat remains optional and not implemented; no mandatory image work is pending.
- **Validation limits:** this was a bounded validation window with synthetic probe strings; it
  confirms the listed real-provider, variant, and permission flows but does not re-exercise every
  automated-test-covered edge case or establish full production readiness. Remaining follow-ups
  above stay open (the Issue #80 host unit follow-up is closed as of Issue #82), so no full
  production-readiness claim is made.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, unit hardening, provisioning, and
  repeat checks.
- [Production configuration applied](2026-12-31-production-configuration.md) — provider, credential
  import, hybrid enablement, trusted project ACLs, and pre-validation state.
- [Image attachments deploy and live verification](2026-12-31-image-attachments-live.md) — deployed
  `4b5f4a1`/schema v9, local bridge images both directions, real-provider bot photo and permission
  Once, cleanup, final state, and limits.
- [Gate G4 live smoke](2026-12-31-gate-g4-smoke.md) — interactive mock-provider smoke, sleep/wake,
  and honest `systemd-inhibit` denial.
- [Operator runbook](../runbook.md) — hybrid state, handoff, triage, and credential hygiene.
- [Secrets and credentials](../secrets.md) — credential storage and rotation.
- [Roadmap](../roadmap.md) — phase status and remaining validation items.
