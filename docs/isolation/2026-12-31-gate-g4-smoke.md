# Gate G4 live smoke (2026-12-31)

- **Date:** 2026-12-31
- **Status:** live Gate G4 verification completed on the target host with the deployed binary from
  main `03df7c2` (Phase 4.4) and SQLite schema v8. The interactive owner-driven live Telegram
  smoke, laptop sleep/wake recovery, and live `systemd-inhibit` probe were exercised together.
  The `systemd-inhibit` request was honestly denied under the hardened `ghostlink` service user
  (no sleep lock held, unit hardening unchanged); this is the sanitized honest-denial outcome
  allowed by Gate G4, and the honest-denial policy was later accepted in Issue #80 (no broad
  polkit exception). Temporary stack and mock LLM were stopped afterwards, and the units remain
  **inactive and disabled at boot** at the time of this smoke. This is not a full
  production-readiness claim. **Follow-up (later on 2026-12-31):** the host was subsequently
  configured for production (OpenCode Go provider, hybrid enablement) and updated through
  `53d9304` to main `4b5f4a1` with SQLite schema v9; Issue #33 image attachments were deployed and
  live-verified in the local bridge and GhostLink bot; see the
  [image attachments live report](2026-12-31-image-attachments-live.md). The smoke results below
  remain the historical record of the earlier `03df7c2`/schema v8 mock-provider step.
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); loopback mock LLM on `127.0.0.1:14099`; OpenCode 2.7.0 on
  `127.0.0.1:4096`; `ghost-linkd.service` (`Type=notify`, inactive after cleanup) and
  `opencode.service` (inactive after cleanup); trusted `[projects]` entry `test-app`; the
  pre-existing unrelated OpenCode on loopback port `49374` was left untouched. The owner's local
  Telegram TUI bridge was stopped for exclusive bot polling during the smoke and restored active
  afterwards. Current repository main `99e2c0b` differs from deployed `03df7c2` only by
  docs/scripts/assets changes; no new binary was deployed for this smoke.
- **Scope:** exclusive owner-driven Telegram smoke of the Phase 3.3/4.1–4.4 paths, laptop
  sleep/wake recovery, live `systemd-inhibit` behavior under the hardened service user, temporary
  config/state test adjustments with restoration, final database/config/permission checks, and
  cleanup. Interactive live tests also covered the stale-confirmation Discard path and the
  >24-hour offline-gap notice; Send anyway, reconciliation, and outbox HTTP 429 retries were not
  pressed individually live (covered by automated tests).
- **Credentials/privacy:** no token, password, Basic auth header, allowlist/user ID, owner chat
  ID, username, hostname, personal path, session ID, or raw private chat content is recorded. Raw
  logs remain outside the repository; only sanitized evidence is summarized here. The only
  message-like strings quoted are synthetic smoke inputs (`printf 'live-mock-ok\n'`, form
  `Smoke choice` with `Alpha`/`Beta`, and `Тест stale gap`). The temporary configuration backup is
  root-only at `/var/backups/ghostlink-4/ghost-link.toml.pre-stale-smoke`.

## Setup and initial state

The local owner Telegram TUI bridge was stopped to give the bot exclusive polling. The loopback
mock LLM, target `opencode.service` (OpenCode 2.7.0), and `ghost-linkd.service` (`Type=notify`,
active) were started through root with schema v8. Startup logs showed `daemon ready`, `outbox
worker started`, and `OpenCode event stream connected`, with no `WARN`/`ERROR` lines.

| Item / table | Initial observation |
| --- | --- |
| Schema | v8 |
| `inbox` | 16 rows |
| `chat_state` | 1 row (session present; project was not stored initially) |
| `runs` | 6 rows |
| `pending_actions` | 1 row |
| `pending_forms` | 0 rows |
| `queued_prompts` | 0 rows |
| `outbox` | 2 rows |
| `runtime_state` | 2 rows |
| Active runs | 0 |

## Interactive Telegram smoke

| Area | Observed | Status |
| --- | --- | --- |
| `/status` | `GhostLink running`, OpenCode connected (2.7.0), project `test-app`, session active, `Model: none`, no active run, pending confirmations 0, pending forms 0 | PASS |
| Project context | `/projects` returned `test-app (current)`; `/project` returned the usage message; `/project test-app` returned `Project already selected: test-app.`; `/new` created a new session | PASS |
| Model catalog and selection | `/models` immediately after `/new` returned `No enabled chat models available for project test-app.` (known cold-start catalog warm-up); retried after a few seconds, it returned 10 models including `mockmock/mock-model`; `/model mockmock/mock-model` selected it; `/status` showed `Model: mockmock/mock-model#default`; `/sessions` listed sessions in the project with the current marker | PASS |
| Streaming and durable outbox | A slow mock stream showed an ephemeral streaming draft in Telegram; the final answer was delivered through the durable outbox (`final answer enqueued in outbox`, `outbox item delivered ... kind="html" purpose="final_answer" attempts=1`, `final answer delivered via outbox ... delivered_rows=1`) | PASS |
| `/cancel` | Active run: `OpenCode interrupt requested by /cancel`, `queued prompts cleared`, `run finalized status="aborted"`, and the outbox `run_notice` was delivered. With no active run, `/cancel` returned the expected `There is no active run to cancel.` | PASS |
| Native draft Stop | Pressing Telegram's native Stop generation button while a slow draft streamed produced `stopped=1` in the poll batch, `OpenCode interrupt requested by native draft stop`, `run finalized status="aborted"`, and outbox `run_notice` delivery | PASS |
| Permission Once | A mock shell tool request showed a card with action `shell`, working directory, full command `printf 'live-mock-ok\n'`, Always rule `Always allow: shell printf *`, and Once/Always/Deny buttons; Once logged `OpenCode permission decision delivered ... decision="once" context="permission once callback"`, the tool completed, and the final answer was delivered through the outbox with `attempts=1` | PASS |
| Permission Deny | Deny logged `OpenCode permission decision delivered ... decision="reject" context="permission deny callback"`, the run finalized as `aborted`, the notice was delivered, and no automatic retry occurred | PASS |
| Form option answer | A mock question card showed `Smoke choice` with options `Alpha`/`Beta` and Cancel; choosing `Alpha` logged `form request controls sent ... fields=1 document=false` and `form answer delivered to OpenCode ... fields=1`, the tool completed, and the final answer was delivered through the outbox with `attempts=1` | PASS |
| Form Cancel | Cancel on a later form logged `form cancellation delivered ... api="cancelled" actions_cleared=1`; the final answer was delivered. One expected benign `WARN` (`message is not modified`) appeared while clearing the inline keyboard | PASS |
| Stale confirmation | For the live stale test only, `/etc/ghostlink/ghost-link.toml` was backed up root-only and `stale_message_secs` was temporarily set to 10, then restored to 300 from backup afterwards (verified). With `ghost-linkd` stopped, the owner sent `Тест stale gap`, waited more than 10 seconds, and the daemon was restarted. The log showed `stale message requires confirmation ... stale_message_secs=10`; pressing Discard logged `stale message discarded`. The Send anyway path was not pressed live | PASS (Discard) |
| Offline gap over 24 hours | For the live test only, `runtime_state.last_poll_at` was temporarily set 25 hours in the past. The log showed `offline gap over 24 hours detected; notice enqueued gap_secs=90026 recipients=1 inserted=1`, followed by outbox delivery (`kind="text" purpose="notification" attempts=1`); the owner received the `GhostLink was offline for more than 24 hours...` notice | PASS |

## Sleep, wake, and sleep inhibitor

| Check | Observed | Status |
| --- | --- | --- |
| Live `systemd-inhibit` during active runs | On every active run the daemon logged `sleep inhibitor active child_pid=...` and about one second later `WARN sleep inhibitor exited early; continuing without sleep lock exit_code=Some(1) success=false`. No GhostLink inhibitor appeared in `systemd-inhibit --list`; runs proceeded normally. Unit hardening was not weakened | PASS (honest denial) |
| Suspend/wake recovery | Baseline MainPIDs for `ghost-linkd` and `opencode` stayed identical across suspend/wake; both units remained `active/running`, `NRestarts=0`, `Result=success`; no crash notice was sent. One expected `WARN polling iteration failed ... backoff_secs=1` appeared after wake. Post-wake Telegram `/status` responded with OpenCode connected, project/session/model intact, no active run, and pending counts 0 | PASS |

## Cleanup and final state

| Check | Observed | Status |
| --- | --- | --- |
| Graceful stop / lifecycle | Graceful stop completed; `runtime_state.clean_shutdown=1`; active runs 0; runs by status: 10 `done` + 10 `aborted`; outbox 32 rows all `done`; `queued_prompts` 0; `pending_actions`/`pending_forms` contain only historical/terminal rows (not active work) | PASS |
| Database integrity | `PRAGMA quick_check=ok`; schema v8 | PASS |
| Config restoration | `stale_message_secs = 300` restored from the root-only backup; config mode `640 root:ghostlink`; backup kept root-only at `/var/backups/ghostlink-4/ghost-link.toml.pre-stale-smoke` | PASS |
| Permissions | State directory `700 ghostlink:ghostlink`; database `600 ghostlink:ghostlink`; token credential `600 root:root`; unchanged | PASS |
| Process and listener cleanup | Target units now inactive and disabled; mock LLM stopped; listeners `4096`/`14099` closed; unrelated real OpenCode on loopback `49374` untouched; owner's local Telegram TUI bridge restored active | PASS |

## Findings, limits, and follow-ups

- **Gate G4 live criteria satisfied:** the 2026-12-30 report recorded the non-interactive
  `kill -9`/watchdog/OpenCode-restart/graceful-stop evidence; this run adds the interactive
  owner-driven live Telegram smoke (streaming drafts, native Stop, durable outbox final answers,
  `/cancel`, permissions, forms, project/session/model context, stale confirmation Discard, and
  >24-hour offline gap notice), laptop sleep/wake recovery, and the honest live
  `systemd-inhibit` outcome.
- **Sleep inhibitor remains best-effort:** under the hardened `ghostlink` service user the
  `systemd-inhibit` child exits with code 1 and no sleep lock is held; the daemon logs a sanitized
  warning and runs continue. Issue #80 accepted keeping this honest denial (no broad polkit
  exception; any future narrow polkit change would require security review and live verification).
- **Minor OpenCode unit finding (resolved 2026-12-31, Issue #82):** `systemctl stop
  opencode.service` left systemd state `ActiveState=failed`/`Result=exit-code`/`ExecMainStatus=143`
  until `systemctl reset-failed` (because the service process exits 143/SIGTERM). Issue #80 added
  `SuccessExitStatus=143` to the repository `deploy/systemd/opencode.service` template, and the
  target host's installed unit was updated and verified later the same day (root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`): `systemd-analyze verify` passed,
  `systemctl stop opencode.service` resulted `ActiveState=inactive`/`Result=success`/
  `ExecMainStatus=143` without `failed`/`reset-failed`, `systemctl start opencode.service`
  returned `active`/`Result=success` and remained `enabled`, and unauthenticated
  `http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact); all other unit lines
  and hardening are unchanged.
- **Production-readiness decisions at the time of this smoke (subsequently resolved):** replace
  the mock provider in `/etc/opencode/opencode.json` with a real trusted provider while preserving
  the 10-rule permission baseline unchanged; decide test bot-token/credentials rotation; decide
  whether to enable the units at boot; write a runbook for "bot is silent" and laptop operations
  (watchdog/restart/offline gap/inhibit). Those production configuration/validation decisions were
  completed later on 2026-12-31; Issue #80 added the `SuccessExitStatus=143` template and its
  host apply/verify was completed later on 2026-12-31 (Issue #82; backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; stop
  `inactive`/`Result=success`/`ExecMainStatus=143`, start `active`+`enabled`, health HTTP 401),
  closing the follow-ups; the honest inhibit-denial policy was accepted and Issue #33 image
  attachments were subsequently completed, deployed on main `4b5f4a1`/schema v9, and live-verified
  later on 2026-12-31 (see the
  [image attachments live report](2026-12-31-image-attachments-live.md)).
- **Not individually exercised live:** stale-message Send anyway, open-confirmation
  reconciliation on startup/reconnect, and outbox HTTP 429 `retry_after` retries were not pressed
  separately in this smoke (covered by automated tests). Interactive smoke used a mock provider
  and synthetic prompts only.
- **No full production-readiness claim:** at the time of this smoke the temporary stack was
  stopped, units remained disabled at boot, and the mock provider/test credentials remained
  configured; later 2026-12-31 steps applied the production configuration and completed the real
  provider validation. This report is not a full production-readiness claim.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and repeat checks.
- [Image attachments deploy and live verification](2026-12-31-image-attachments-live.md) — later
  `4b5f4a1`/schema v9 deploy and live image verification in the local bridge and GhostLink bot.
- [Live Phase 4 redeploy and Gate G4 technical smoke](2026-12-30-live-redeploy-4.md) — previous
  target-host redeploy, schema v6→v8 migration, and non-interactive Gate G4 technical smoke.
- [Live Phase 3.4 redeploy](2026-12-29-live-redeploy-3.4.md) — earlier target-host redeploy and
  startup smoke.
- [Roadmap](../roadmap.md) — Phase 4 status and Gate G4 exit criteria.
- [Configuration](../configuration.md) — laptop/systemd operational behavior.
- [Security model](../security.md) — invariants, threat controls, and deployment checklist.
- [Secrets and credentials](../secrets.md) — credential layout, delivery, and rotation.
