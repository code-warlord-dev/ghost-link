# Roadmap

> **Current stage:** **P1.7 host cutover executed on 2027-01-02** on the target host with release
> `ghost-linkd` built from main `d1f1e43` (SHA256
> `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`; SQLite schema migrated
> v9→v10 with verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`). Final
> state: `ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active on
> loopback `127.0.0.1:4096`, owner local `ghostlink-telegram-bridge.service` inactive+disabled
> (emergency-only fallback, no autostart), legacy user-local OpenCode port `49374`
> stopped/decommissioned, owner TUI wrapper outside this repository routed to `4096`, owner TUI
> session migrated and `/resume` bound to the same session (mode default `pult`). P1.5 manual
> mirror smoke and P1.6 alias/marker pilot checks completed in the P1.7 pilot; pilot/cutover/
> fallback/reboot evidence is in the
> [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md). Issue #136
> full-session mirror in both modes and unconditional Telegram-origin marker (ADR-0008) are
> implemented repository-side with host deployment pending an owner local-admin window. P1.8
> security gate (I1–I15, including expanded full-session mirror review) and P2.1–P2.3 remain
> pending; voice remains disabled/postponed with no `[voice]`,
> model is unchanged (`opencode-go/deepseek-v4.1-flash`), no `--auto`, 10-rule OpenCode baseline
> and hardening unchanged; no full production-readiness claim. Repository main `d1f1e43` also
> includes the P0.1 report, ADR-0007 P1.1–P1.6, P1.7 readiness (Issue #128), and the
> multi-backend backlog (Issue #129/PR #131).
> Earlier: **Issue #95 opt-in voice messages** implemented in repository code/tests (explicit
> `[voice] transcription_model` disabled by default, location-scoped audio-capable
> chat/transcription model validation, Ogg/Opus 10 MiB / 1–300 s with `OggS`+`OpusHead` magic,
> single-attempt experimental transcription endpoint with trimmed ≤20,000-char transient
> transcript, schema v9 unchanged with v2 `attachment_json` voice metadata, mock/end-to-end
> tests), following merged **Issue #94 single PDF documents** (main `1ef394a`) and **Issue #93
> multi-image albums** (main `1a1650f`), accepted **ADR-0006** (Issue #91), the OpenCode media
> spike (Issue #88), and read-only health-check tooling (Issue #87). **Issue #33 image
> attachments are complete and live-verified (2026-12-31) on the target host with deployed main
> `4b5f4a1` and SQLite schema v9** (deployed later the same day; see the Issue #33 section
> below). **Phase 4.4 laptop/systemd
> operations complete. The live
> Phase 4 redeploy
> plus non-interactive Gate G4 technical smoke passed on the target host (2026-12-30, main
> `03df7c2`, schema v8), Gate G4 live verification completed on 2026-12-31 (interactive
> owner-driven live Telegram smoke, laptop sleep/wake recovery, and a live `systemd-inhibit` probe
> with an honest denial under the hardened service user — no sleep lock held, hardening unchanged;
> see the [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md)), and the earlier
> final production validation completed on 2026-12-31 with the then-deployed binary from main
> `53d9304` (historical; later updated the same day to `4b5f4a1`/schema v9; Issue #76 model
> variant feature; SHA256
> `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backup
> `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`). The production configuration applied on
> 2026-12-31 (Issue #74) uses `/etc/opencode/opencode.json` with the built-in OpenCode Go provider
> model `opencode-go/deepseek-v4.1-flash`, mock provider removed, and the 10-rule permission
> baseline unchanged; the OpenCode Go OAuth credential is stored in the agent-owned OpenCode data
> store; the current bot token was kept without rotation; 8 trusted projects (7 from the owner's
> projects root plus the existing test project) are configured with ACLs and scoped git
> `safe.directory` entries; and enablement is hybrid — `opencode.service` is enabled at boot and
> active while `ghost-linkd.service` remains disabled and inactive for manual starts with the
> local Telegram TUI bridge active and owning the bot by default. The final validation required
> switching the installed `ghost-linkd.service` from `ProtectHome=true` to `ProtectHome=read-only`
> so trusted project paths under `/home` pass startup validation (previous unit backup
> `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`; `/home` stays non-writable
> and OS permissions/ACLs protect owner home/SSH/non-trusted files; all other hardening lines
> unchanged), then passed the real OpenCode Go `/variant` flow (`/variant max`/`default`, refused
> `/variant turbo`, `/model ...#high`), `/models` (42 models), a real prompt (`GHOSTLINK_REAL_OK`
> via outbox), and a real permission Once flow (`printf 'ghostlink-real-permission-ok\n'` via
> outbox); `systemd-inhibit` remained honestly denied, cleanup recorded `clean_shutdown=1`,
> schema v8 at that step, `quick_check=ok`, runs 12 done + 10 aborted, outbox 50 rows all done,
> and final units `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive,
> local bridge active. Issue #80 added `SuccessExitStatus=143` to the `deploy/systemd/opencode.service`
> template, and the target host's installed unit was updated and verified on 2026-12-31 (Issue
> #82; root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`):
> `systemd-analyze verify` passed, requested stop ended `inactive`/`Result=success`/
> `ExecMainStatus=143` without `reset-failed`, start returned `active`/`Result=success` and
> `enabled`, unauthenticated `127.0.0.1:4096/api/info` returned HTTP 401, and the final state is
> `opencode.service` active+enabled, `ghost-linkd.service` inactive+disabled, local bridge active.
> **Issue #33 image attachments completed and live-verified (2026-12-31):** daemon support merged
> in main `4b5f4a1` (PR #84; schema v9: allowlisted private-chat photos and JPEG/PNG/WebP image
> documents up to 10 MiB, one per message, optional caption as prompt text, bounded
> `getFile`/file-endpoint download with magic validation, transient OpenCode prompt `files` data
> URL, polite refusals, stale/busy/queued metadata persistence without bytes/logs) and the release
> `ghost-linkd` built from `4b5f4a1` (SHA256
> `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) was deployed to the target
> host with SQLite schema v9 migrated in place from v8 preserving rows (root-only backups
> `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
> `/var/backups/ghostlink-4/ghost-link.db.pre-v9`). The owner's local TUI bridge outside the
> repository was updated for images both ways (Telegram→TUI up to 10 MiB; TUI→Telegram `sendPhoto`
> up to 4 images per message; 31 loopback bridge tests), and the GhostLink bot was live-verified
> with the real OpenCode Go provider (real JPEG photo prompt through the durable outbox, real
> `shell` permission approved Once; metadata-only SQLite and 0 base64/data URLs in the journal).
> Final state: `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive (hybrid
> manual), local bridge active, schema v9. Limits: one image per Telegram message, ≤10 MiB,
> JPEG/PNG/WebP only; no albums/grouping, voice/PDF/other docs, or outbound bot images; local
> bridge TUI→Telegram supports up to 4 images per message. The `systemd-inhibit` honest-denial
> policy is accepted (no broad polkit exception; optional future narrow change requires security
> review and live verification), hybrid manual `ghost-linkd` is kept, Issue #33 is complete, and
> optional Phase 5 Cloudflare heartbeat remains optional and not implemented. No full
> production-readiness claim is made. See the
> [production configuration report](isolation/2026-12-31-production-configuration.md), the
> [final production validation report](isolation/2026-12-31-production-validation.md), the
> [image attachments live report](isolation/2026-12-31-image-attachments-live.md), and the
> [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). Phase 3.3 native draft Stop
> and Phase 4.3 recovery remain complete (2026-12-30, mock-tested).
> Phase 4.4 adds systemd notify/watchdog integration, graceful SIGTERM/SIGINT shutdown, best-effort
> sleep inhibition during active runs, a clean-shutdown crash marker with a deduplicated
> content-free restart notice, and updated systemd unit templates (`Type=notify`, `WatchdogSec=60`)
> with hardening preserved; see the Phase 4.4 entry below.
> Phase 4.3a (schema v8 `runtime_state`, strict stale `message.date` confirmation with full
> content/document before one-time TTL Send anyway / Discard, and >24-hour offline gap notice
> through the durable outbox once per incident) remains implemented as described below. Phase
> 4.3.1 adds startup/SSE-reconnect reconciliation of open OpenCode confirmations: single-attempt
> session-scoped `GET /api/session/{id}/permission` and `/form` reads for relevant safe-ID
> sessions (active runs, local pending permission actions, active forms; deduplicated and capped
> at 64), fail-safe per session on any read error/malformed response (keep local UI/state, static
> logs, no automatic decisions), stale local permission actions/active forms absent server-side
> invalidated locally with expiry tasks aborted and keyboards removed without backend
> decision/cancel calls, server-pending entries unknown locally recovered through the normal full
> escaped UI/document-before-buttons/TTL/fail-closed flow, and local progress/Always/siblings/
> submitting/terminal semantics preserved with no duplicate UI or backend decisions. Phase 4.2
> remains complete (schema v7 durable outbox with normalized 429 `retry_after`, bounded
> network/5xx backoff+jitter, startup recovery, HTML/document fallbacks, and final-answer dedupe;
> interactive UI stays direct/ephemeral) and Phase 4.1 streaming drafts remain as implemented.
> Repository schema and target-host schema are now v10 (Issue #109 / ADR-0007 P1.1: metadata-only
> `chat_settings`, `session_aliases`, and `bridge_cursors` with verified pre-v10 backup and
> migration checks; health-check default 10, `--expected-schema 9` rollback support; deployed in
> P1.7 on 2027-01-02). ADR-0007 P1.2 ingress rate limits/I15 (Issue #117), P1.3 scoped
> command-menu lifecycle (Issue #119), P1.4 pult/bridge modes `/mode` (Issue #121), P1.5 bounded
> reverse TUI→Telegram mirror (Issue #123, extended by Issue #136/ADR-0008 to full-session
> user/assistant mirroring in both modes with bounded pagination/origin dedupe and the distinct
> assistant signature; Issue #136 host deploy pending owner local-admin window), and P1.6 session
> aliases/durable switch markers (Issue #125) are implemented in repository code/tests and
> deployed on the target host in the P1.7 release; the mandatory P1.5 manual mirror smoke and P1.6
> pilot checks completed in the P1.7 pilot. P1.7 host deploy/cutover/fallback/reboot evidence is recorded (Issue #128 supplied
> repository readiness: `--mode cutover` health-check and cutover/reboot/fallback/rollback
> runbook), while P1.8 security gate and P2.1–P2.3 remain pending (see the
> [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md)). Schema v9 had
> added the attachment metadata columns; Phase
> 4.3.1, native draft Stop, and Phase 4.4 added no migration. The Phase 4
> live redeploy to main `03df7c2` completed on 2026-12-30: SQLite migrated in place from v6 to v8
> preserving existing rows, and the startup plus non-interactive Gate G4 technical smoke passed
> (`Type=notify`/watchdog startup, `kill -9` restart with one content-free outbox crash notice,
> OpenCode restart SSE reconnect, watchdog timeout restart with notice, and graceful stop with
> clean marker). The temporary stack was stopped after the smoke; the 2026-12-31 production
> configuration then set hybrid enablement (`opencode.service` enabled/active, `ghost-linkd.service`
> disabled/inactive for manual starts, local Telegram TUI bridge active and owning the bot by
> default), replaced the mock provider with the built-in OpenCode Go model
> `opencode-go/deepseek-v4.1-flash`, imported the provider credential into the agent-owned store,
> kept the current bot token, and configured 8 trusted projects with ACLs. Gate G4 live
> verification completed on 2026-12-31 (interactive owner-driven live Telegram smoke, sleep/wake
> recovery, and honest `systemd-inhibit` denial; Send anyway, reconciliation, and outbox HTTP 429
> retries were not pressed individually live and remain covered by automated tests); see the
> [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). Earlier final production
> validation completed on 2026-12-31 with the then-deployed binary from main `53d9304`, the real
> OpenCode Go provider, and the `ProtectHome=read-only` unit fix; see the
> [final production validation report](isolation/2026-12-31-production-validation.md). Issue #80
> added the `SuccessExitStatus=143` template change and host apply/verify was completed the same
> day (Issue #82; backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; stop
> `inactive`/`Result=success`/`ExecMainStatus=143`, start active+enabled, health 401), closing the
> follow-ups; accepted the honest `systemd-inhibit` denial policy, kept hybrid manual
> `ghost-linkd`, and Issue #33 image support was subsequently completed and live-verified on
> 2026-12-31 on deployed `4b5f4a1`/schema v9 (see the
> [image attachments live report](isolation/2026-12-31-image-attachments-live.md)); see the
> [production configuration report](isolation/2026-12-31-production-configuration.md). Phase 3.4 (trusted work context and
> models) and its live redeploy were completed on 2026-12-29: `/projects`, `/project <name>`,
> `/sessions`, `/resume <session-id>`, `/models`, `/model <provider/model>`, selected-project
> `/new` and auto-create sessions, richer `/status` with project/session/model and pending counts,
> SQLite schema v6, and exact trusted-path session verification (mock-tested). The target host's
> `ghost-linkd` binary and systemd units were updated to main `33445d4`, SQLite migrated in place
> from v3 to v6 preserving all rows, and a startup smoke with OpenCode 2.7.0 and the loopback mock
> provider passed; see the [Phase 3.4 live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md).
> The Phase 4 redeploy followed on 2026-12-30 (see the
> [Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md)), and the Gate G4 live
> smoke completed on 2026-12-31 (see the
> [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md)). The production configuration
> applied on 2026-12-31 uses the built-in OpenCode Go provider model `opencode-go/deepseek-v4.1-flash`
> with the mock provider removed and the 10-rule baseline unchanged, keeps the current bot token,
> enables/activates `opencode.service` while keeping `ghost-linkd.service` disabled/inactive for
> manual starts (local bridge active and owning the bot by default), and configures 8 trusted
> projects with ACLs; the final real-provider validation completed on 2026-12-31 with the
> `ProtectHome=read-only` unit fix; Issue #80 then updated the stop-exit template, and host
> apply/verify was completed 2026-12-31 (Issue #82; backup
> `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; stop
> `inactive`/`Result=success`/`ExecMainStatus=143`, start active+enabled, health 401), closing
> the follow-ups; accepted the honest inhibit-denial policy, kept hybrid manual `ghost-linkd`, and
> Issue #33 image support was subsequently completed and live-verified on 2026-12-31 on deployed
> `4b5f4a1`/schema v9 (see the
> [image attachments live report](isolation/2026-12-31-image-attachments-live.md)); see the
> [production configuration report](isolation/2026-12-31-production-configuration.md) and the
> [final production validation report](isolation/2026-12-31-production-validation.md). Phase 3.3 is complete: basic
> cancellation (`/cancel` / `/stop`) shipped in Phase 2.3c, and native draft Stop (`can_stop` /
> `keep_on_stop`, typed `stopped_message_generation` with allowlisted private `chat.id` admission,
> one interrupt per run, draft suppression, and queue clear on success) was completed on
> 2026-12-30 (mock-tested). Phase 2
> is complete: Phase 2.1–2.4 cover the Telegram polling runtime, SQLite inbox/queue, OpenCode
> HTTP/SSE adapter, `/new`, plain-text prompts, `/status`, `/cancel` (`/stop`), busy-session
> Queue / Interrupt-and-send buttons, one-time TTL pending actions, local queued prompts,
> reconciliation, and formatted HTML final answers with code-fence-preserving splitting and
> `sendDocument` delivery. Phase 3.1 adds
> permission confirmations: `permission.asked`/`permission.replied` handling, full command/resources
> with HTML escaping, long-content document delivery before buttons, Once / Always / Deny buttons,
> exact `save[]` Always preview, reject clearing session siblings, expiry auto-reject once, and
> `editMessageReplyMarkup` stale-keyboard cleanup. Phase 3.2 adds form handling: `form.created`,
> `form.replied`, and `form.cancelled` for active runs, HTML-escaped form rendering with
> document-before-controls for long content, option callbacks + Cancel, durable multi-field pending
> state, free-text routing with option-only reminders, one-shot `reply_form`/`cancel_form`, expiry
> cancellation, and terminal/reconcile cleanup. Phase 3.4a adds trusted project/session context:
> config-only `/projects` and `/project`, project-scoped `/sessions`/`/resume` with exact
> location and active-run checks, selected-project session creation, richer `/status` with
> project/session/pending confirmation and form counts, and schema v6 selected-project state.
> Phase 3.4b adds project-scoped `/models` and `/model <provider/model>`: a validated, sorted,
> capped, sanitized model catalog for the current trusted directory, exact enabled-model selection
> after current-session location and active-run checks, a single `POST /api/session/{id}/model`
> with no retries, and a model line (`provider/model[#variant]`, `none`, or `unavailable`) in
> `/status`. At that 2026-12-31 stage the target host ran the deployed `4b5f4a1` binary (SHA256
> `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) and schema v9 database after
> the 2026-12-31 image attachment deployment/migration and live verification (the earlier
> `53d9304`/schema v8 2026-12-31 final production validation and 2026-12-30 live redeploy /
> non-interactive Gate G4 technical smoke remain historical); Gate G4 live verification completed
> on 2026-12-31 (interactive live Telegram smoke, sleep/wake, honest inhibit denial). The
> 2026-12-31 production configuration
> applied the OpenCode Go provider model `opencode-go/deepseek-v4.1-flash` (mock removed, 10-rule
> baseline unchanged), imported the provider OAuth credential into the agent-owned store, kept the
> current bot token, configured 8 trusted projects with ACLs, and set hybrid enablement at that
> time (historical; superseded by the P1.7 cutover on 2027-01-02: `opencode.service` enabled+active,
> `ghost-linkd.service` enabled+active sole poller, owner local bridge inactive+disabled; see the
> [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md)) — `opencode.service` enabled/active,
> `ghost-linkd.service` disabled/inactive for manual starts, local bridge active and owning the
> bot by default. The installed `ghost-linkd.service` uses
> `ProtectHome=read-only` after the final validation fixed startup validation of trusted projects
> under `/home`; the final validation passed `/variant`, real prompt, and real permission flows,
> and cleaned up with `clean_shutdown=1`. Issue #80 added `SuccessExitStatus=143` to the
> `opencode.service` template, and the target host's installed unit was updated and verified on
> 2026-12-31 (Issue #82; backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`;
> stop `inactive`/`Result=success`/`ExecMainStatus=143`, start active+enabled, health 401),
> closing the follow-ups; accepted the `systemd-inhibit` honest-denial policy, and Issue #33 image
> attachments were subsequently completed and live-verified on
> 2026-12-31 on deployed `4b5f4a1`/schema v9 (daemon + owner's local TUI bridge both directions,
> real OpenCode Go photo prompt + permission Once); see the
> [image attachments live report](isolation/2026-12-31-image-attachments-live.md), the
> [production configuration report](isolation/2026-12-31-production-configuration.md) and the
> [final production validation report](isolation/2026-12-31-production-validation.md).
>
> **Phase 1 is complete (2026-12-29):** Gate G1 isolation is closed and the Phase 1.3 live bot run
> passed with a real test bot token and a mock OpenCode provider (`/start`, `/new`, `/status`,
> plain-text prompt → mock reply). The 2026-12-31 production configuration replaced the mock
> provider with the built-in OpenCode Go model `opencode-go/deepseek-v4.1-flash` (10-rule baseline
> unchanged), imported the provider OAuth credential into the agent-owned store, kept the current
> bot token, configured 8 trusted projects with ACLs, enabled/activated `opencode.service`, and
> kept `ghost-linkd.service` disabled/inactive for manual starts with the local bridge owning the
> bot by default; the final real-provider validation completed on 2026-12-31 on deployed `53d9304`
> with the `ProtectHome=read-only` unit fix; Issue #80 then added the `SuccessExitStatus=143`
> template, and host apply/verify was completed 2026-12-31 (Issue #82; backup
> `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; stop
> `inactive`/`Result=success`/`ExecMainStatus=143`, start active+enabled, health 401), closing
> the follow-ups; accepted honest inhibit denial, kept hybrid manual `ghost-linkd`, and Issue #33
> image support was completed and live-verified on 2026-12-31 on deployed `4b5f4a1`/schema v9 (see
> the [image attachments live report](isolation/2026-12-31-image-attachments-live.md)).
> Phase 2.1 is complete (2026-12-29): the Telegram adapter and ingress filter (2.1a) plus the SQLite
> inbox, single-instance lock, token loading, polling loop, offset-after-inbox ordering, and
> duplicate suppression (2.1b) are implemented and tested against a local mock Bot API. Phase 2.2 is
> complete (2026-12-29): the thin `ghost-link-opencode` adapter is fixture/mock-tested (loopback
> Basic auth, pinned OpenCode 2.7.0 JSON health, session/prompt/interrupt/permissions/forms,
> incremental SSE parser and stream, read methods). Phase 1.2 dev sandbox and templates are complete
> (2026-12-29): bubblewrap isolation checks, the OpenCode 2.7.0 permission baseline, deploy
> templates, and the sanitized
> [bubblewrap sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md) are published. **Gate G1
> (isolation) is closed on the target host (2026-12-29):** real OS users/ACLs, the fixed
> `opencode.service` (`XDG_CONFIG_HOME=/etc`), effective permissions and live tool calls,
> `LoadCredential=`, rollback, and cleanup were verified; Phase 1.3 then verified the real Telegram
> flow with a test bot token and a mock provider; see the
> [target-host verification report](isolation/2026-12-29-target-host-verification.md). Phase 0 is
> complete (2026-12-29): D1–D4 are accepted, the
> [OpenCode 2.7.0 API spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md) and fixtures are
> published, and **Gate G0 is closed**.
>
> This roadmap follows the Russian development plan and turns it into phase outcomes, gates, and
> exit criteria. Phase sizes are relative (`S`, `M`, `L`), not calendar promises.

## Principles

- **MVP first.** Phases 0–3 form the MVP. Without explicit confirmations the bot is either useless
  or dangerous.
- **Security gates are real gates.** A phase does not close on configuration alone; it closes on
  verified behavior, preferably demonstrated in a test environment.
- **Scope discipline.** Voice, web UI, multi-user support, and other expansions wait until after
  Phase 6.
- **One focused change at a time.** Work is split into atomic issues and PRs; the orchestrator keeps
  [`STATE.md`](../STATE.md), [`NEXT.md`](../NEXT.md), and [`CHANGELOG.md`](../CHANGELOG.md) current.

## Phase overview

| Phase | Size | Outcome | Status |
| --- | --- | --- | --- |
| Bootstrap | S | Public repository, governance, CI baseline, security hygiene, agent workspace. | Done |
| 0. Research and decisions | S | Planning decisions D1–D4 accepted as ADRs; OpenCode 2.7.0 API fixtures captured. | Done — Gate G0 closed |
| 1. Foundation and isolation | M | Workspace, CI for Rust, validated config, sandboxed agent, secrets delivery. | Done — Gate G1 closed; Phase 1.3 live bot run passed (mock OpenCode provider); production provider configured 2026-12-31 (OpenCode Go, mock removed); final real-provider validation passed 2026-12-31 |
| 2. MVP dialogue | M | Prompt and answer from the phone; stranger gets silence; restart-safe. | Done — Phase 2.1–2.4 complete (dialogue, busy controls/queue/`/cancel`, formatted output/documents; mock-tested) |
| 3. Agent control | L | Permissions, questions, cancellation, projects, sessions, models. | Implementation done (mock-tested) — Phase 3.1 permissions, Phase 3.2 forms/questions, Phase 3.3 `/cancel` + native draft Stop, and Phase 3.4 trusted project/session/model context plus `/variant` done; target-host redeploy done, interactive live smoke and real-provider validation completed 2026-12-31 |
| 4. Reliability | M | Streaming, outbox, recovery after kill/sleep, systemd operation. | Implementation complete (mock-tested; schema v9) — Phase 3.3 native draft Stop, Phase 4.1 streaming drafts, Phase 4.2 durable outbox, Phase 4.3a stale confirmations + >24h gap reporting, Phase 4.3.1 open-confirmation reconciliation, and Phase 4.4 systemd watchdog/notify, graceful shutdown, sleep inhibition, and crash notices done; live redeploy and non-interactive Gate G4 technical smoke passed 2026-12-30; Gate G4 live verification completed 2026-12-31 (interactive smoke, sleep/wake, accepted honest inhibit denial); production configuration applied 2026-12-31 (OpenCode Go provider, 8 trusted projects with ACLs; at that time hybrid enablement: opencode enabled/active, ghost-linkd disabled/manual, local bridge owned bot); final production validation completed 2026-12-31 on deployed `53d9304` (real provider `/variant`, prompt, and permission flows; `ProtectHome=read-only` unit sync); Issue #80 added `SuccessExitStatus=143` to the opencode template; host apply verified 2026-12-31 (Issue #82: stop inactive/success ExecMainStatus 143, start active+enabled, health 401), accepted honest inhibit denial; Issue #33 image attachments completed and live-verified 2026-12-31 on deployed `4b5f4a1`/schema v9 (v8→v9 migration preserving rows, local bridge images both directions, real OpenCode Go photo prompt + permission Once, metadata-only DB/logs); Issue #93 multi-image albums merged in main `1a1650f` (1–10 images, 30 MiB total, schema v9 v2 metadata list); Issue #94 single PDF documents merged in main `1ef394a` (10 MiB, `%PDF-`, bounded local `pdftotext`, schema v9 PDF metadata); Issue #95 opt-in voice messages merged in main `f5d64a4` (explicit `[voice] transcription_model` disabled by default, location-scoped audio-capable catalog validation, single-attempt experimental transcription endpoint, transient transcript ≤20,000 chars, schema v9 voice metadata); P0.1 media deploy/live verification completed 2027-01-02 on deployed `f5d64a4`/schema v9 (synthetic two-image album and 622-byte PDF with 47 extracted chars delivered through durable outbox; `pdftotext` 26.12.0 verified as `ghostlink`; voice temporary probe failed, owner postponed voice, config reverted to pre-media without `[voice]`, voice disabled/not live-verified); see [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md); repository main `d1f1e43` includes the P0.1 report, ADR-0007 P1.1–P1.6 code/tests, P1.7 readiness (Issue #128), and multi-backend backlog (Issue #129/PR #131); P1.7 host execution completed 2027-01-02 on deployed `d1f1e43`/schema v10 (P1.5/P1.6 pilot smoke, cutover with `ghost-linkd` enabled+active sole poller, owner bridge inactive+disabled, legacy port `49374` retired, owner TUI routed to `4096`, fallback safeguards/smoke, reboot health checks PASS); see [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md); Issue #136 full-session mirror/marker implementation repository-side with host deploy pending owner local-admin window; P1.8 security gate (including expanded mirror review) and P2.1–P2.3 pending; optional Phase 5 not implemented; no full production-readiness claim |
| 5. External heartbeat | S | Optional Cloudflare Worker alert when the laptop goes silent. | Optional — not implemented; any future work requires a scoped Issue/ADR |
| 6. Verification and release | M | Tests, attack scenarios, checklist, runbook, first release. | Planned |

## Phase 0 — Research and decisions

**Goal:** reduce uncertainty before writing production code.

- **0.1 Evaluate existing bots — done (2026-12-29).** Desk review with source inspection of
  `grinev/opencode-telegram-bot`, `jaygupta17/opencode2-telegram`,
  `bani2016up/opencode-telegram-bot`, and `artickc/opencode-telegram-bot`, plus excluded candidates,
  against the invariants. No live pilot was run because the gaps are structural and no test bot was
  provisioned. Decision D1: build our own Rust daemon and borrow UX ideas only — see
  [ADR-0003](adr/0003-build-custom-rust-daemon.md).
- **0.2 OpenCode API spike — done (2026-12-29).** Ran an isolated live spike on the official
  OpenCode **2.7.0** binary (SHA256
  `da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60`) with a local mock provider and
  no real credentials, projects, or Telegram calls. Verified Basic auth and JSON `/api/info` health,
  session/prompt idempotency and `delivery`/`resume`, volatile SSE with no replay, default `serve`
  experimental log no-replay, permissions `once`/`always`/`reject`, `opencode_api` allow/ask/deny
  and no self-approval via `opencode://`, `external_directory` file-tool behavior with the shell
  caveat, forms, interrupt, and foreground `opencode serve` not auto-resuming after `SIGKILL`.
  36 sanitized fixtures and the report are in
  [docs/spikes/2026-12-29-opencode-v2.7.0-api](spikes/2026-12-29-opencode-v2.7.0-api/README.md).
- **0.3 Open WebUI only if needed — closed by D2.** Open WebUI is excluded from the architecture;
  revisit only with a new ADR if browser chat or history becomes a requirement.
- **0.4 Record decisions — done (2026-12-29).** Accepted
  [ADR-0002](adr/0002-toolchain-and-dependency-policy.md) (D4),
  [ADR-0003](adr/0003-build-custom-rust-daemon.md) (D1),
  [ADR-0004](adr/0004-direct-opencode-api-backend.md) (D2), and
  [ADR-0005](adr/0005-telegram-long-polling-transport.md) (D3).

**Gate G0 — closed (2026-12-29).** Evidence: accepted ADRs ADR-0002 to ADR-0005; real permission
requests observed on isolated OpenCode 2.7.0 (shell `once`/`always`/`reject` and `opencode_api`
`ask`); 36 sanitized fixtures committed in
[docs/spikes/2026-12-29-opencode-v2.7.0-api/fixtures](spikes/2026-12-29-opencode-v2.7.0-api/fixtures/);
OpenCode 2.7.0 pinned with the SHA256 above; `opencode_api` `allow`/`ask`/`deny` and no
self-approval via `opencode://`, plus `external_directory` file-tool behavior and its shell caveat,
were live-verified; `execute` is a Code Mode action gate documented from source and default
behavior, with end-to-end deny listed under "Carried forward" below. The baseline is recorded in the
[Security model](security.md#6-opencode-permission-baseline).

**Carried forward (not blocking Gate G0):** Telegram crate live check (no test bot available),
`--service` auto-resume, pending permissions/forms across restart, `interrupt?resume=true`, `execute`
deny end-to-end with real calls, other `opencode_api` methods/routes, saved-rule `PATCH`,
concurrent permission replies, SSE slow-consumer overflow and rate limits, and non-x64 binaries.

**Exit criteria (met):** decisions recorded; API spec and SSE samples stored; 2.7.0 permission
findings verified and documented; build decision made (D1).

## Phase 1 — Foundation and isolation

**Goal:** a safe skeleton before any chat feature works.

- **1.1 Repository, workspace, configuration, and logging — done (2026-12-29).** Cargo workspace
  matching the planned crates (`ghost-link-core`, `ghost-link-tg`, `ghost-link-opencode`,
  `ghost-link-store`, `ghost-linkd`) on the latest stable Rust (1.101.0) and edition 2024, per
  [ADR-0002](adr/0002-toolchain-and-dependency-policy.md), with `Cargo.lock` and `deny.toml` for
  cargo-deny 0.22.3; CI runs `fmt`, `clippy -D warnings`, `test`, and `cargo deny`; Cargo Dependabot
  enabled; `Rust checks` enforced in the live `main` ruleset. Added fail-fast TOML configuration
  with strict unknown-field rejection and validation of the numeric allowlist, loopback-only
  OpenCode URL, trusted project directories, and timeouts, plus the `--config`/`--check-config` CLI
  ([Configuration](configuration.md)); `Redacted<T>` and structured `tracing` logs record
  identifiers, statuses, counts, and timeouts only — never message text, project paths, allowlist
  IDs, or tokens — with tests covering validation and redaction.
- **1.2 Agent sandbox — done (2026-12-29).** Added the production OpenCode 2.7.0 permission
  baseline in `deploy/opencode/opencode.json` (`ask` on edit/shell, `allow` on `git status`, `deny`
  on `*.env`, `*.env.*`, `git push`, `external_directory`, `opencode_api`, and `execute`), systemd
  unit templates for separate `ghostlink`/`agent` OS users with `LoadCredential=` wiring and
  hardening, the root-free `scripts/isolation-check.sh` bubblewrap smoke test (9/9 checks), and a
  live OpenCode 2.7.0 + mock-provider verification inside bubblewrap (15/15 checks, including
  `execute` deny end-to-end and `opencode_api` deny). Production model, provisioning, and
  target-host verification procedure are in [Isolation](isolation.md); bubblewrap evidence is in the
  [bubblewrap report](isolation/2026-12-29-bubblewrap-sandbox.md). Target-host verification on
  2026-12-29 created real `ghostlink`/`agent` OS users, verified ownership/modes/ACLs and 42/42 OS
  isolation read tests, ran the fixed `opencode.service` (`XDG_CONFIG_HOME=/etc`) with 20/20
  systemd/runtime checks, verified the effective `/api/agent` baseline (10 appended rules, 27 total)
  and 16/16 live tool-call checks, `LoadCredential=` delivery via a transient `ghostlink` unit, and
  worktree rollback and 27/27 cleanup checks; evidence is in the
  [target-host verification report](isolation/2026-12-29-target-host-verification.md).
- **1.3 Bot and secrets — done (2026-12-29, live test with mock OpenCode provider).** The bot token
  was delivered via systemd `LoadCredential=` from the root-only credential file, the owner's numeric
  Telegram user ID allowlist was configured, and `ghost-linkd` was rebuilt/installed from main
  `a7d4073` (Phase 2.3b). The fixed `opencode.service` and `ghost-linkd.service` were started
  manually (units remain disabled at boot), with a mock provider on `127.0.0.1:14099` and OpenCode
  2.7.0 on `127.0.0.1:4096`; real Telegram `/start`, `/new`, `/status` (connected, version 2.7.0),
  and a plain-text prompt → mock reply were verified, and logs/SQLite state confirmed the daemon
  active with completed inbox/runs and no active run. **Production note:** replace the test-only
  mock provider in `/etc/opencode/opencode.json` with a real trusted provider (preserving the 10-rule
  baseline), decide whether to keep or rotate the test token/credentials, and decide whether to
  enable the units; see the
  [target-host report](isolation/2026-12-29-target-host-verification.md#live-telegram-run-phase-13-2026-12-29).

**Gate G1 (isolation) — closed on the target host (2026-12-29).** Demonstrated with commands, not
assumed — the agent OS user cannot read the bot token, the daemon's database, `~/.ssh`, or files
outside allowed projects. Dev-sandbox evidence (bubblewrap smoke test 9/9 and live OpenCode baseline
15/15) is in the [sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md); target-host
OS-user/ACL/systemd/credential verification (42/42 OS isolation checks, 20/20 unit runtime checks,
16/16 live tool-call checks, `LoadCredential=` delivery, rollback/cleanup) is in the
[target-host verification report](isolation/2026-12-29-target-host-verification.md). Criteria and
repeat commands are in [Isolation](isolation.md#gate-g1-status). The Phase 1.3 live bot run was
completed after Gate G1 closed (2026-12-29) with a test bot token and mock provider; Gate G1 stays
closed.

## Phase 2 — MVP dialogue

**Goal:** a question from the phone reaches the agent and the answer comes back safely.

- **2.1 Telegram adapter — done (2026-12-29).** Phase 2.1a added `ghost-link-core::ingress` pure
  admission (`admit_update`: reject missing sender, non-allowlisted numeric `from.id`, and
  non-private chats before parsing; no message text in rejection reasons) and strict parsing for
  `/start`, `/help`, `/new`, `/status` with an optional `@botname` suffix and surrounding whitespace,
  plus the token-safe `ghost-link-tg` Bot API client (`deleteWebhook`, `setMyCommands`, `getUpdates`
  with JSON `timeout`/`allowed_updates`/optional `offset` and poll HTTP timeout `timeout + 10s`,
  `sendMessage`, HTTPS-or-loopback-HTTP base URL validation, disabled redirects, preserved API
  errors, sanitized transport errors, and token-redacted `Debug`). Phase 2.1b added the
  `ghost-link-store` SQLite inbox with `PRAGMA user_version` migrations (unique `update_id`,
  `received`/`dispatching`/`done` transitions, `0600` file mode), `fs4` single-instance lock,
  state-directory resolution (`--state-dir`/`GHOSTLINK_STATE_DIR`, systemd `STATE_DIRECTORY`, XDG,
  `$HOME`) with `0700` mode, Telegram token loading from `$CREDENTIALS_DIRECTORY/telegram_bot_token`
  (fallback `TELEGRAM_BOT_TOKEN`) into `Redacted<String>`, and the `ghost-linkd` polling loop:
  `deleteWebhook` and `setMyCommands` at startup, `allowed_updates` (`message`, `callback_query`,
  `stopped_message_generation`), inbox write before offset advance, duplicate `update_id`
  suppression, silent drop for unauthorized/group/unsupported updates, and basic dispatch replies
  for `/start`, `/help`, `/new`, `/status` and plain text (honest stubs because the OpenCode backend
  is not connected yet). Local mock Bot API tests verify request order, offset confirmation,
  credential/lock/store behavior, and redaction; no live Telegram token or calls were made.
- **2.2 OpenCode adapter — done (2026-12-29).** Thin `ghost-link-opencode` client with loopback-only
  HTTP(S) base URL validation, Basic auth (`opencode` + `Redacted` password), redirects disabled,
  sanitized errors/debug, and a pinned 2.7.0 JSON health check (rejects HTML/other non-JSON 200 and
  version mismatch). Typed methods: idempotent session create and prompt with explicit
  `delivery: queue|steer` / `resume` and single-attempt no-auto-replay calls, interrupt
  (`?resume=`), permission reply (`decision`), saved-permission list/delete, and form reply/cancel;
  manual incremental SSE parser (`SseParser`) and `EventStream` for `/api/event` with heartbeats,
  chunk boundaries, multi-line data, and unknown event kinds; typed permission/form decoders.
  Contract tests from the Phase 0.2 fixtures plus loopback mock HTTP/SSE tests (49 tests, no real
  network or credentials). SSE reconnect/backoff and reconciliation remain Phase 2.3.
- **2.3a Core run state, persistence, and read methods — done (2026-12-29).** Added the pure
  `ghost-link-core::run` state machine (`running`/`awaiting_input`/`done`/`failed`/`aborted`,
  active/terminal flags, explicit transitions with no terminal revival), the busy-session prompt
  decision (`StartNow`/`Queue`/`InterruptAndSend`, requiring an explicit choice during an active
  run), and the dispatch certainty rule (only never-sent prompts may retry automatically). Upgraded
  `ghost-link-store` to schema v2 with in-place v1-to-v2 migration preserving inbox rows:
  `chat_state` (get/set/clear session mapping) and `runs` (typed `RunRecord`, core-validated
  transitions, partial unique index enforcing one active run per session, explicit
  `ActiveRunExists`/`InvalidRunTransition` errors). Added OpenCode read methods for reconciliation:
  typed session messages with assistant-text extraction (`GET /api/session/{id}/message`, `{data,
  cursor}` newest-first) and active-session listing (`GET /api/session/active`,
  `{data: {ses...: {type: "running"}}}`), both single-attempt, Basic-authenticated, and sanitized.
  Contract tests from the Phase 0.2 fixtures and loopback mock-server tests added; the daemon is not
  wired yet.
- **2.3b Minimal dialogue wiring — done (2026-12-29, mock-tested).** OpenCode password loading from
  `$CREDENTIALS_DIRECTORY/opencode_password` (fallback `OPENCODE_PASSWORD`) into `Redacted<String>`
  and daemon `OpencodeClient` construction; `/start`/`/help` static replies; `/new` creates a session
  with a client `ses_<uuid>` ID in the deterministic first trusted project (sorted `[projects]`
  entry until `/project` exists), stores `chat_state`, and is blocked while the current session has
  an active run; plain text auto-creates a session when needed, enforces one active run per session
  (busy text reply), creates a `running` run with a client `msg_<uuid>` prompt ID, sends exactly one
  `delivery: queue`, `resume: true` prompt, marks the run `failed` with an honest reply on API error,
  and never automatically replays; `/status` reports backend health/version or offline plus active
  run state and works offline. A concurrent OpenCode SSE loop subscribes to `/api/event`, handles
  `session.execution.succeeded`/`failed`/`interrupted`, fetches `session_messages` to deliver final
  assistant text (split at 4096 characters) or concise failure/interruption notices, ignores unknown
  events, and reconciles active runs on every connect/reconnect via `active_sessions` and
  `session_messages` with bounded 1s–30s exponential backoff and jitter. Reconciliation verifies the
  newest user message ID against the run's prompt ID so older turns are never reused, and never
  calls `prompt`. Loopback mock Telegram/OpenCode tests cover `/new`, prompts, busy handling,
  failures, SSE events, disconnect/reconnect, restart-like reconciliation, and delivery-once
  behavior; no real network or credentials were used. `uuid` 1.30.0 added (no `deny.toml` change).
- **2.3c Busy UX, callbacks, and `/cancel` — done (2026-12-29, mock-tested).** Busy prompts now
  send inline Queue / Interrupt and send buttons and persist one-time TTL pending actions bound to
  `from.id`/chat/session; callback queries pass separate ingress admission and are guarded by an
  atomic pending-action take; `/cancel` (`/stop`) requests OpenCode interrupt and clears the local
  queue. SQLite schema v3 adds `pending_actions` and `queued_prompts` with in-place migrations;
  queued prompts dispatch once after terminal runs (priority first, then FIFO). Loopback mock
  Telegram/OpenCode tests cover busy buttons, queue/interrupt sequencing, wrong-user/expired/double
  click callbacks, cancel success/failure, and schema migration; no real network or credentials.
- **2.4 Telegram output — done (2026-12-29, mock-tested).** Added `ghost-link-tg`
  `send_formatted_message` with `parse_mode` validation and multipart `sendDocument` uploads with
  filename/caption/size validation, `.md`/`.txt` MIME selection, and token-safe errors (`reqwest`
  `multipart`). Added a pure `ghost-linkd` output module with a safe Markdown→Telegram HTML formatter
  (escaped text/attributes, `http`/`https` links only, Telegram-supported tags only, generic
  fallbacks for images/tables/footnotes) and a UTF-16-aware splitter that preserves fenced code
  blocks by closing and reopening them across chunks within a 4000-unit budget. Agent final answers
  use HTML chunks with plain-text fallback on Telegram parse/entity rejection (no HTML retry); answers
  over 12,000 UTF-16 units are sent as `ghostlink-response.md` with a caption and fall back to
  chunked delivery if the upload fails; control replies remain plain. Uses latest compatible
  `pulldown-cmark` 0.13.6; loopback mock tests cover formatting, splitting, multipart upload, and
  delivery fallbacks; no real network or credentials. Workspace total: 290 tests plus 1 doctest.

**Gate G2:** `/new`, a question, and an answer work from the phone; an unauthorized account gets
silence; restarting the daemon does not duplicate a prompt.

## Phase 3 — Agent control

**Goal:** the agent can do real work under explicit human control.

- **3.1 Permission confirmations — done (2026-12-29, mock-tested).** `permission.asked` /
  `permission.replied` events are handled for sessions with an active GhostLink run; duplicate
  request IDs are ignored. The HTML message shows action, directory, all resources (full
  `resources[0]`), metadata, and `save[]` with untrusted content escaped; requests over 3500 UTF-16
  units are delivered as `permission-request-<short>.txt` before buttons (upload failure shows no
  buttons and denies fail-closed). Once / Always / Deny buttons use compact callback data
  (`po:`/`pa:`/`pd:`) mapped to kind-checked one-time TTL `pending_actions` bound to `from.id`/chat;
  Always opens a fresh `permission_always_confirm` (`ya:`/`yn:`) showing the exact `save[]` rule
  before `reply_permission(always)`. Deny/reject sends `reply_permission(reject)` once, invalidates
  sibling permission actions and keyboards, and clears stale inline keyboards via
  `editMessageReplyMarkup` best-effort. Background TTL expiry atomically claims the action and
  session siblings, sends `reject` once, notifies the chat, and never retries; `permission.replied`
  events and reconciliation clean local actions/keyboards without duplicate decisions. SQLite schema
  v4 adds message IDs and permission context to `pending_actions` with stepwise migration and
  redacted `Debug`. Loopback mock tests cover schema v4, callback data, `editMessageReplyMarkup`,
  Once/Always/Deny flows, sibling clearing, short-TTL expiry, `permission.replied`, reconcile,
  long-content documents, and failed uploads; workspace total 319 tests plus 1 doctest.
- **3.2 Agent questions — done (2026-12-29, mock-tested).** Handles `form.created`,
  `form.replied`, and `form.cancelled` for sessions with an active GhostLink run; duplicate form
  IDs and forms without an active run are ignored safely. Full form content (title, fields,
  descriptions, options with labels/descriptions, free-text hints) is rendered as escaped Telegram
  HTML, or sent as `form-request-<short>.txt` before controls when over 3500 UTF-16 units; document
  or controls delivery failure shows no answer buttons and cancels fail-safe via `cancel_form` with
  a notice. Compact callbacks `fo:<key>:<index>` (validated option index) and `fc:<key>` map to
  kind-checked, one-time, from/chat/session/form-bound TTL `form_choice` actions; multi-field forms
  advance sequentially with fresh prompts/keyboards and submit one complete `answer` map via
  `reply_form`. Free-text owner messages route to the current field only when `custom` is true or
  options are empty; option-only text gets a reminder instead of a prompt/busy action. Cancel and
  TTL expiry call `cancel_form` once; `form.replied`/`form.cancelled` events and terminal/cancel
  run finalization clear local state and keyboards without backend calls; reconciliation resumes
  undelivered prompts, expires persisted forms, and cleans interrupted submissions without
  resubmitting. SQLite schema v5 adds `pending_forms`, `pending_actions.form_id`, redacted `Debug`,
  and atomic claims/invalidation. Loopback mock tests cover schema v5 migration, escaped rendering,
  long-form documents/failures, option/free-text multi-field flows, Cancel/expiry races,
  settlement events, reconcile/restart, and poller admission; workspace total 339 tests plus 1
  doctest.
- **3.3 Cancellation — done (2026-12-30, mock-tested).** Basic `/cancel` (`/stop`) via OpenCode
  interrupt shipped in Phase 2.3c; native draft Stop completes Phase 3.3:
  `ghost-link-tg` adds `DraftOptions` (`can_stop`/`keep_on_stop`, omitted from JSON when false)
  and `send_message_draft_with_options` while keeping `send_message_draft` compatible; streaming
  drafts send both flags `true` so Telegram shows the Stop button and keeps the draft visible on
  stop. `getUpdates` parses `stopped_message_generation` into a typed update carrying only
  `update_id`, optional numeric `chat.id`/chat kind, positive `draft_id`, and optional
  `message_thread_id` (no `from.id`, no raw payloads; malformed fields stay absent or become
  `Unsupported`). `ghost-link-core::ingress` adds pure `admit_stopped_generation` requiring a
  strictly private chat with positive numeric `chat.id` in the allowlist and a positive
  `draft_id`, rejecting strangers, groups, channels, and missing/malformed chat or draft fields
  silently. The poller handles stopped updates without `inbox` rows: rejected updates advance
  the offset with no backend/Telegram action, and admitted stops call
  `Dialogue::handle_stopped_generation(chat_id, draft_id)` before acknowledging and increment
  `PollReport.stopped`. Only an active run with `id == draft_id` and `run.chat_id == chat_id` is
  eligible; an atomic per-run native-stop claim allows at most one interrupt
  (`?resume=false`) per run, duplicate/replayed/unknown/inactive/wrong-chat stops are ignored,
  drafts are stopped and suppressed for that run, queued prompts are cleared on success (aligned
  with `/cancel`), no immediate chat/callback reply is sent, and the terminal aborted notice still
  comes from the interrupted event/reconciliation. Interrupt failure leaves the run and queue
  unchanged, logs only identifiers and static error kind/status, enqueues one static informational
  notice through the outbox, and never retries automatically; duplicate stops cannot re-interrupt
  or re-notify. Loopback mock/unit tests cover Telegram parsing/flag serialization/validation,
  core admission cases, and daemon success/failure/duplicate/wrong-chat/inactive/queue/
  draft-suppression/offset/SSE-notice/log redaction flows. Workspace total after this change:
  481 tests plus 1 doctest (new +14: core +3, Telegram +3, daemon +8). Schema stays v8; no new
  crates, real network, secrets, or host changes; target host remains `33445d4`/schema v6/units
  disabled. Limitations: the per-run native-stop claim is in memory (a crash after a successful
  interrupt before offset acknowledgement allows one redelivered stop to interrupt again after
  restart); an already in-flight draft request may reach Telegram once at stop; a stop racing with
  normal completion may still deliver the final answer; an interrupt-failure informational notice
  is outboxed and may be delayed/retried.
- **3.4a Trusted project/session context — done (2026-12-29, mock-tested).** `/projects`,
  `/project <name>`, `/sessions`, `/resume <session-id>`, selected-project `/new` and plain-text
  auto-create sessions, and richer `/status` context are implemented. `ghost-link-core` adds
  argument-aware command parsing with strict validation (one validated project-name argument that
  rejects path-like input, one safe-session-ID argument, bot suffix support, and content-free
  errors). `ghost-link-store` schema v6 adds `chat_state.project_name` via a stepwise v5→v6
  migration preserving all rows, with CRUD and atomic project-switch-and-clear-session methods.
  `ghost-link-opencode` adds typed `list_sessions` (`GET /api/session` with exact encoded trusted
  directory, bounded `limit`, `order=desc`, and `parentID=null`) and `get_session`
  (`GET /api/session/{id}`) with safe path-segment IDs, strict response validation, `SessionInfo`,
  and sanitized errors. `/project` accepts only trusted `[projects]` keys, blocks during an active
  run, and clears the current session mapping when switching; stale stored project names fall back
  to the sorted default and repair state. `/sessions` filters to the current project path and
  renders sanitized/truncated titles; `/resume` requires an exact trusted location match and an
  idle target (fails closed if active state cannot be verified), stores the session, and never
  sends a prompt or retries. `/status` shows backend health/version or offline, project name
  (never a path), session, active run, and pending permission/confirmation and active-form counts;
  the model line and `/models`/`/model` were completed in Phase 3.4b. Loopback mock tests cover
  parsing, v6 migration, client list/get request/response/sanitization, project/session flows,
  active-run blocks, and status; workspace total at the end of 3.4a was 359 tests plus 1 doctest.
  `/system` and `/tools` are out of MVP scope.
- **3.4b Models and final `/status` — done (2026-12-29, mock-tested).** `ghost-link-core` adds
  strict no-argument `/models` and one-argument `/model <provider/model>` commands with bounded
  provider/model identifier validation (first `/` splits provider and model, allowing
  provider-qualified model IDs with `/`, `:`, `@`, `.`, `_`, `-`), content-free errors, and
  redacted `Debug`; `/help` and the Telegram command menu list both commands. `ghost-link-opencode`
  adds `ModelRef`, optional `Session.model`, minimal tolerant `ModelInfo`, `list_models(directory)`
  (`GET /api/model?location[directory]=...&types=chat`, single attempt, directory/error scrub,
  safe bounded returned IDs), and `set_session_model(session_id, model)` (`POST
  /api/session/{id}/model` with `{"model":{"id":...,"providerID":...}}` and optional variant,
  expected `204`, single attempt, validation before network, model/credential scrubbing).
  `ghost-linkd` implements read-only `/models` (enabled models only, deduplicated and sorted by
  provider/model, sanitized names, current marker via session lookup, cap of 30 with count/hint;
  works during an active run), `/model` (requires trusted project and current session mapping,
  blocks active runs, verifies exact current session location, requires an exact enabled catalog
  match for the trusted project, then one `POST` with no automatic retry and no local model
  persistence), and the `/status` model line (`providerID/modelID#variant`, `none`, or
  `unavailable`; offline avoids extra session lookup; other lines remain resilient). SQLite schema
  stays v6: model selection lives in OpenCode session state. Loopback mock tests cover parsing,
  adapter requests/responses/sanitization/no-retry, `/models` listing/filtering/marker/active-run/
  empty/error/cap, `/model` success/blocks/mismatch/API errors/unknown models, and `/status` model
  states; workspace total 374 tests plus 1 doctest. `/system` and `/tools` remain out of MVP scope.
- **3.4 live redeploy — done (2026-12-29, startup smoke with mock provider).** On the target host,
  `ghost-linkd` was rebuilt from main `33445d4` and installed as `/usr/local/bin/ghost-linkd`
  (`root:root` `0755`), the current `deploy/systemd/ghost-linkd.service` and
  `deploy/systemd/opencode.service` units were installed, `systemd-analyze verify` and
  `ghost-linkd --check-config` passed, and previous binary/config/database/units were backed up in
  a root-only directory. SQLite migrated in place from schema v3 to v6 preserving existing rows
  (`inbox` 16, `chat_state` 1, `runs` 6, consumed `pending_actions` 1; post-start `pending_forms` 0,
  `queued_prompts` 0, active runs 0, `quick_check` ok). The startup smoke passed against OpenCode
  2.7.0 (`/api/info` 401 unauthenticated / 200 with Basic auth) and the loopback mock provider:
  services active and stable (`NRestarts=0`, `Result=success`), daemon as `ghostlink` and OpenCode
  as `agent`, clean sanitized startup journal (0 WARN/ERROR, no secrets), expected Telegram command
  menu, loopback-only listeners, untouched unrelated service on port 49374, and unchanged
  permissions. Model catalog warm-up was verified: a cold OpenCode returns 0 models before any
  session, then 10 enabled chat models (including `mockmock/mock-model`) after creating a session
  and waiting roughly 0.5–1.2 seconds; the temporary smoke session was deleted. The temporary stack
  was stopped afterwards and both units remain disabled at boot. Interactive owner-driven live
  Telegram smoke of permissions/forms/context/models, real trusted provider replacement,
  credentials/rotation, and unit enablement remain open; no full production-readiness claim. See
  the [live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md).

**Gate G3:** a task such as "fix the failing test and run it" completes from the phone end-to-end,
including one denied permission and one cancelled run.

## Phase 4 — Reliability

**Goal:** survive real laptop life without manual database surgery.

- **4.1 Streaming — done (2026-12-30, mock-tested).** Adds `sendMessageDraft` to the Telegram
  client (positive private `chat_id`, positive `draft_id`, UTF-16 `text` limit of 4096, strict
  `true` result, sanitized single-attempt errors) and minimal tolerant OpenCode decoders for
  `session.text.started`/`delta`/`ended` and `session.tool.*` lifecycle events (payloads redacted
  in `Debug`). A per-run draft controller in `ghost-linkd` accumulates assistant text, shows only
  a short sanitized tool name/status line (`Tool: <name> — running/completed/failed`, generic when
  no safe name is available; no raw JSON, arguments, commands, or errors), truncates safely to
  4096 UTF-16 code units with an ellipsis, and sends changed-only coalesced previews throttled to
  at least one second (production default 1s; configurable in tests). Drafts only target active
  GhostLink runs in positive private chats, use the positive run ID as a distinct `draft_id`, are
  never persisted in SQLite (schema stays v6) or logged, and ignore malformed/unknown/other-session/
  duplicate/stale events without content logs. Draft failures are non-fatal (static error
  kind/code debug logs); pending draft tasks are aborted and awaited before final answers, notices,
  `/cancel`, successful interrupts, queued next runs, and reconciliation cleanup. Final answers
  still use the existing normal `sendMessage`/document pipeline unchanged (Phase 4.2 now routes
  final answers through the durable outbox). Workspace total at Phase 4.1: 393 tests plus 1
  doctest (new +19: Telegram client +3, OpenCode contract +2, daemon controller + integration
  +14); no new dependencies (`deny.toml` unchanged), no real network/secrets, and no live redeploy
  for Phase 4.1 yet (target host remains on `33445d4` / units disabled). Native draft Stop
  (`can_stop` / `keep_on_stop` / `stopped_message_generation`) was completed in Phase 3.3 on
  2026-12-30; streaming drafts now include both Stop flags.
- **4.2 Delivery — done (2026-12-30, mock-tested).** Adds schema v7 `outbox` via stepwise
  v6→v7 migration preserving existing rows, with text/HTML/document payloads, fallback payloads,
  notification/final-answer/run-notice purposes, deterministic dedupe keys, statuses
  (`pending`/`sending`/`done`/`failed`/`superseded`), attempts, millisecond `next_attempt_at`,
  optional sent message ID, and static `last_error_kind`; terminal rows clear payload/fallback/
  filename/caption (with `PRAGMA secure_delete=ON`) and `Debug` redacts content. `ghost-link-tg`
  parses HTTP/error-code-429 `parameters.retry_after` as a positive JSON integer clamped to 86,400
  seconds, ignores malformed/negative/zero/fractional values, and keeps token-safe sanitized
  single-attempt API calls. `ghost-linkd` adds a single background outbox worker started at daemon
  startup: wakes on enqueue and next due time, never holds the DB mutex across network awaits,
  recovers interrupted `sending` rows to due-now pending, claims strict global FIFO by ID, and
  delivers replies/notices/final answers. HTTP 429 schedules at `retry_after` (never earlier);
  missing/zero/malformed falls back to bounded exponential backoff with jitter (base 1 s, cap
  5 min; retries continue across a 10-minute outage); transport drops/timeouts and 5xx retry;
  other non-retryable 4xx mark rows failed with static logging. HTML 400 parse/entity rejections
  convert current and subsequent final-answer chunks to plain text; permanent document rejection
  atomically supersedes the document with chunked fallback rows; transient document errors retry.
  Final answers use deterministic `final:<run_id>:...` dedupe keys and mark a run `Done` only after
  all rows are delivered; reconciliation skips already-queued final answers and finalizes runs
  whose rows were already delivered before a crash; queued next prompts start only after terminal
  final-answer/run-notice delivery and cleanup; permanent final-answer failure marks the run
  `Failed` and enqueues one notice without prompt replay. Interactive busy/permission/form
  keyboards/documents, cleanup edits, callback-answer queries, and streaming drafts stay direct
  and ephemeral (never outboxed/retried); notices after fail-closed interactive denials may use
  the outbox. Loopback mock/unit tests cover Telegram 429 normalization/redaction, v6→v7 migration,
  outbox enqueue/dedupe/FIFO/retry/scrub/recovery/fallback/Debug/validation, worker network-drop
  retries, 429 not-before timing, 10-minute capped retries, final-answer gating/queue/reconcile
  dedupe, crash-finalization, HTML plain fallback, document success/transient retry/permanent
  fallback, non-retryable notification failure, restart recovery of sending rows, interactive
  exclusion, and no-content logging. Workspace total: 416 tests plus 1 doctest (new +23: Telegram
  +1, store +6, daemon +16); no new crates (`tokio` sync feature enabled; `deny.toml` unchanged),
  no real network/secrets; target host remains `33445d4`/schema v6/units disabled. Limitations:
  strict global FIFO head-of-line blocking; document fallback chunks are newly appended rows;
  ambiguous timeout/crash may duplicate informational messages; narrow crash gaps remain between
  terminal transition/cleanup and starting the next queued prompt. Gate G4 remains open.
- **4.3a Recovery part 1: stale updates and long offline gaps — done (2026-12-30, mock-tested).**
  `ghost-link-core` adds stale-message callback actions `sa:<key>` (Send anyway) and `sd:<key>`
  (Discard) with strict parser/64-byte/key checks and redacted `Debug`, plus the pure
  `is_message_stale` strict boundary check (`now - message.date > stale_message_secs`, future
  timestamps not stale). `ghost-link-store` adds schema v8 via stepwise v7→v8 migration preserving
  all rows (`inbox`, `chat_state`, `runs`, `pending_actions`, `pending_forms`, `queued_prompts`,
  `outbox`): `runtime_state(key, value, updated_at)` for small numeric markers such as
  `last_poll_at` (validated keys, no content), plus stale-action listing and atomic expiry claim;
  stale pending actions use kind `stale_message` with stored prompt text, redacted `Debug`, wrong
  kind never consumes, and TTL/from/chat binding is enforced by the existing atomic take.
  `ghost-linkd` checks stale dates before any command, form, busy, or prompt dispatch: textual
  stale messages create one-time TTL (`confirmation_ttl_secs`) pending action and show the full
  original message escaped in HTML with Send anyway / Discard buttons (long content becomes a
  `stale-message-<short>.txt` document sent before the buttons; document upload failure shows no
  buttons, creates no action, and posts a fail-closed notice; keyboard send failure consumes the
  action and notifies fail-closed). Confirm consumes the action atomically, removes the keyboard
  best-effort, and dispatches the stored message once through the normal fresh path (same command
  parser; plain text follows normal prompt/busy/queue/current free-text form handling; nothing is
  routed to a form or busy UI before confirmation); prompt failures follow existing no-retry
  semantics. Discard consumes and cleans up without backend calls; expired/wrong-user/group/
  malformed/replayed callbacks answer unavailable and never execute. Pending stale actions persist
  across restart; unexpired actions survive reconciliation, expired actions are claimed and cleared
  with a notice on reconcile; lazy TTL rejection is the minimum and no background expiry timer is
  added. The poller records `last_poll_at` in `runtime_state` after every successful `getUpdates`
  (including empty responses; failed polls leave it unchanged), never reports on first start, and
  on a strict >24-hour gap enqueues one durable outbox notice per allowlisted private chat with a
  per-incident dedupe key `offline-gap:<previous>:<chat_id>` before advancing `last_poll_at`; clock
  skew/future timestamps are preserved without false gaps; stale messages arriving after a gap are
  still confirmed. Loopback mock/unit tests cover core callback/freshness boundaries, schema
  v7→v8 migration and runtime-state/stale-action store behavior, stale plain text/commands/long
  documents/failures/escaped HTML/TTL/wrong user/expiry/reconcile/restart/form and busy current
  state/duplicate updates and callbacks/no-content logs, and gap first-start/boundaries/failed
  polls/outbox recipients/dedupe/restart/clock skew/extreme gaps/stale-after-gap/no-ID logs.
  Workspace total: 441 tests plus 1 doctest (new +25: core +2, store +4, daemon +19); no new
  crates (`deny.toml` unchanged), no real network/secrets; target host remains `33445d4`/schema
  v6/units disabled. Limitations: the poller reports the gap on the first successful poll (not
  before a failed first poll); stale expiry UI cleanup runs lazily on callback rejection or
  reconciliation (no background expiry task); narrow crash windows remain around stale
  action-create→keyboard-send and action-consume→dispatch (one-time safe, never duplicates);
  non-text/blank stale messages receive the static only-text reply with no action.
- **4.3.1 Open-confirmation reconciliation — done (2026-12-30, mock-tested).**
  `ghost-link-opencode` adds `session_permissions` (`GET /api/session/{id}/permission`) and
  `session_forms` (`GET /api/session/{id}/form`): safe session-ID validation before path creation,
  tolerant `{data:[...]}` parsing, blank ID rejection, session-ID consistency checks, safe form
  IDs, optional form `state` and unknown fields tolerated, sanitized session-scrubbed API errors,
  and exactly one HTTP attempt with no retry. `ghost-link-store` adds targeted
  `invalidate_pending_permission_action_for_session`, which atomically consumes one unconsumed
  permission action only when key/kind/session match (isolating busy/form/stale/other-session
  rows) with no schema migration (schema stays v8). `ghost-linkd` runs
  `reconcile_server_confirmations` on startup and every SSE reconnect before local form/permission
  expiry/resume and before run finalization: relevant sessions are gathered from active runs,
  unconsumed local permission actions, and active forms (safe IDs, deterministic dedup, capped at
  64), and both session reads are performed without holding the store mutex across awaits. If
  either read fails or is malformed, that session fails safe — local actions/forms/UI remain
  untouched, only static IDs/error kinds/HTTP statuses are logged, no automatic permission/form
  decision or cancellation is sent, other sessions continue, and existing local expiry/resume
  still runs. When reads succeed, local permission actions absent from the server pending list
  are atomically consumed per key/session, expiry tasks aborted, and stale keyboards removed
  best-effort with no `reply_permission` call; local active forms absent (or reporting a
  non-`pending` state) are invalidated to cancelled with content/action cleanup and no
  `cancel_form` call. Server-pending permissions/forms unknown locally pass through the normal
  event handlers (active-run positive-private owner required, full escaped content or document
  before buttons/controls, TTL actions/expiry, fail-closed delivery deny/cancel); no decision is
  ever auto-sent. Existing local actions/forms still pending server-side keep keys, keyboards,
  Always/sibling state, and form `current_field`/answers; request IDs already seen locally
  (including failed replies) are never re-shown/resubmitted, and locally active/submitting/terminal
  forms are never recreated or reset (`submitting` cleanup still runs without resubmission). An
  SSE-connect integration test verifies reconciliation on connect/reconnect. Loopback mock/unit
  tests cover client request paths/auth/fixtures/validation/sanitization/no retry and reconcile
  recovery/dedup/long documents/delivery failures/local invalidation/progress preservation/Always
  and sibling behavior/fetch and malformed errors/multi-session isolation/inactive sessions/
  seen or terminal suppression/submitting cleanup/TTL expiry/repeated passes/no-content logs.
  Workspace total: 467 tests plus 1 doctest (new +26: opencode +6, store +1, daemon +19 including
  events integration and non-pending form-state handling). No new crates (`deny.toml` unchanged), no real network/secrets/host
  changes; target host remains `33445d4`/schema v6/units disabled. Limitations: reconciliation
  runs on startup/SSE reconnect (not a continuous poller); a failed list read leaves local
  confirmation UI unchanged until a later successful reconciliation or TTL expiry; recovered
  permission UI has no `Working directory:` line because the session list endpoint does not carry
  the event location; a permission/form whose earlier reply failed remains pending in OpenCode
  until the run ends/interrupts/expires elsewhere but is never re-shown or resubmitted
  automatically; narrow crash windows remain around server-read→action-create/keyboard-send.
- **4.4 Laptop operations — done (2026-12-30; live technical smoke passed 2026-12-30 and Gate G4
  live smoke completed 2026-12-31, honest `systemd-inhibit` denial).**
  `ghost-linkd` implements a minimal dependency-free `sd_notify` client over
  `std::os::unix::net::UnixDatagram` (`NOTIFY_SOCKET` filesystem path or Linux abstract `@name`;
  unset/empty disables; invalid values log one static warning and disable; 4 KiB message cap):
  sends `READY=1` after credentials/Telegram setup, lifecycle markers, the outbox worker, sleep
  inhibitor monitor, watchdog, and loop tasks are ready; sends `STOPPING=1` on SIGTERM/SIGINT; and
  sends `WATCHDOG=1` every `WATCHDOG_USEC/3` clamped to 1 s–1 h (`WATCHDOG_PID` mismatch, invalid
  or zero values disable; the first failure logs once with static metadata only, never raw data,
  and never fails the daemon or a run). `run_daemon` handles SIGTERM/SIGINT, cancels poll/event
  loops and backoff sleeps via a watch-based shutdown signal (cancelling pending HTTP/SSE waits,
  bounded-waiting/aborting background tasks, and aborting streaming draft workers/expiry tasks),
  stops the outbox worker without discarding persisted pending rows, and writes the clean-shutdown
  marker before exiting 0. `--check-config` and
  fallible startup error behavior are unchanged. While `store.active_runs()` is non-empty, a
  best-effort sleep inhibitor monitor (1 s poll) holds one
  `systemd-inhibit --what=sleep --who=GhostLink --why=Active OpenCode run --mode=block cat` child
  with piped stdin and `/dev/null` output; closing stdin releases the lock when runs go idle;
  spawn failures and early exits log static kind/exit status and are not retried until the next
  idle→active transition; the child receives a cleared environment with a minimal `PATH`; and
  shutdown releases and reaps the child. Schema v8 `runtime_state` stores numeric `clean_shutdown`
  (`0` running/unclean, `1` clean stop) and `last_started_at` (Unix ms): startup after a previous
  `0` enqueues one content-free deduplicated outbox notice
  (`crash-restart:<previous_start>:<chat_id>`) per allowlisted positive private chat, while first
  start and clean restart stay silent; markers are written only after fallible startup steps and
  before `READY=1`, and the clean marker is written after loops/tasks stop.
  `deploy/systemd/ghost-linkd.service` uses `Type=notify`, `NotifyAccess=main`, `WatchdogSec=60`,
  `TimeoutStartSec=30`, `TimeoutStopSec=20` while keeping `Restart=on-failure`, `RestartSec=5`,
  and all hardening lines; `opencode.service` stays `Type=simple` with `Restart=on-failure` because
  OpenCode 2.7.0 does not implement `sd_notify`. Long-task completion remains reported through the
  existing final-answer and run-notice rows in the durable outbox. Local tests (temp Unix sockets,
  loopback mocks, `/bin/cat`/safe shell scripts) cover notify formatting/limits/path+abstract
  sends, watchdog env parsing/interval bounds/loop pings, shutdown-channel and loop cancellation,
  inhibitor command/state machine/monitor/shutdown-reap, and crash markers/notices/dedupe/clean
  shutdown/log redaction. Workspace total: 508 tests plus 1 doctest (new +27: daemon unit tests
  262→289); no new crates, schema stays v8, no real systemd/D-Bus/polkit/network/secrets/host
  changes. Limitations: sleep inhibition is best-effort and may be denied by polkit under the
  hardened service identity (`systemd-inhibit` must also be on `PATH`); the inhibitor reacts within
  one poll interval; a watchdog timeout restarts only after the configured interval; a crash in the
  narrow window after the startup marker update but before `READY=1` can produce a restart notice;
  the 2026-12-30 live redeploy technical smoke passed `systemd-analyze verify`, `kill -9` restart
  with outbox crash notice, OpenCode restart SSE reconnect, watchdog timeout restart with notice,
  and graceful stop on the target host. The 2026-12-31 Gate G4 live smoke verified the interactive
  owner-driven Telegram paths, sleep/wake recovery, and the live `systemd-inhibit` probe; under
  the hardened service user the inhibitor request was honestly denied (`exit_code=Some(1)`, no
  sleep lock held, runs continued normally, hardening unchanged); Issue #80 accepted keeping this
  honest denial (no broad polkit exception; optional future narrow polkit change requires security
  review and live verification). Issue #82 later verified the target-host `opencode.service`
  `SuccessExitStatus=143` apply/clean stop/start on 2026-12-31. See the
  [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).

**Gate G4 and final production validation (completed 2026-12-31 — real provider and honest
`systemd-inhibit` denial):** implementation support is complete — Phase 3.3 native draft Stop,
Phase 4.1 streaming drafts,
Phase 4.2 durable outbox, Phase 4.3a stale confirmation + >24h gap reporting, Phase 4.3.1
open-confirmation reconciliation, and Phase 4.4 laptop/systemd operations are implemented and
mock-tested. The live redeploy to then-current main (schema v8) and the non-interactive technical smoke
passed on 2026-12-30 (`Type=notify`/watchdog startup, `kill -9` and watchdog restart with one
content-free outbox notice each, OpenCode restart reconnect, graceful stop with clean marker); see
the [Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md). The 2026-12-31 live
smoke completed the remaining Gate G4 evidence: interactive owner-driven live Telegram smoke of
the Phase 3.3/4.1–4.4 paths (`/status`, projects/sessions/models plus cold-start `/models` warm-up,
streaming drafts with durable outbox final answers, `/cancel`, native draft Stop, permission
Once/Deny, form option/Cancel, stale confirmation Discard, >24-hour offline gap notice), laptop
sleep/wake recovery (unchanged MainPIDs, `NRestarts=0`, no crash notice, post-wake `/status`
intact), and a live `systemd-inhibit` probe under the hardened service user that was honestly
denied with a sanitized log and no sleep lock held; cleanup restored config/state, stopped the
temporary stack, and confirmed `clean_shutdown=1`, outbox 32 rows all `done`, `quick_check` ok,
schema v8, and unchanged permissions; see the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). Limits/caveats: Send anyway,
reconciliation, and outbox HTTP 429 retries were not pressed individually live (covered by
automated tests); the sleep inhibitor is best-effort and Issue #80 accepted keeping the honest
denial (no broad polkit exception; any future narrow change needs security review/live
verification; do not weaken hardening); `systemctl stop opencode.service` originally left
`ActiveState=failed`/`Result=exit-code`/`ExecMainStatus=143` until `reset-failed`, so Issue #80
added `SuccessExitStatus=143` to the template and the target host's installed unit was updated
and verified on 2026-12-31 (Issue #82; root-only backup
`/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze verify` passed,
stop `inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`, start
`active`/`Result=success`+`enabled`, health HTTP 401).
The 2026-12-31 production configuration applied the built-in OpenCode Go provider model
`opencode-go/deepseek-v4.1-flash` (mock removed, 10-rule baseline unchanged, provider OAuth
credential in the agent-owned store), kept the current bot token, configured 8 trusted projects
with ACLs, and set hybrid enablement: `opencode.service` enabled/active, `ghost-linkd.service`
disabled/inactive for manual starts, local Telegram TUI bridge active and owning the bot by default.
The 2026-12-31 final production validation then deployed the release `ghost-linkd` from main
`53d9304` (Issue #76 variant feature; SHA256
`9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backup
`/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`). Startup validation initially failed because
`ProtectHome=true` hid trusted project paths under `/home` (`project <name> path must be an
existing directory`); bind mounts did not help, so the installed unit switched to
`ProtectHome=read-only` (no bind lines; previous unit backup
`/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`; `/home` stays non-writable and
OS permissions/ACLs protect owner home/SSH/non-trusted files; all other hardening lines
unchanged) and the repo template was synced. `systemd-analyze verify` and `--check-config` as
`ghostlink` passed, and with the local bridge handed off the real OpenCode Go flows passed:
`/help` listed `/variant <name>`, `/projects` listed 8 trusted projects, `/models` returned 42
models including `opencode-go/deepseek-v4.1-flash`, `/variant max`/`default` and `/model ...#high`
updated `/status` (unknown `/variant turbo` refused with bounded list `high, low, max (use
'default' to reset).`), a synthetic prompt returned `GHOSTLINK_REAL_OK` through the outbox
(`attempts=1`), and a permission card for `printf 'ghostlink-real-permission-ok\n'` was approved
Once (`decision="once"`), executed with output `ghostlink-real-permission-ok`, and delivered
through the outbox (`attempts=1`). `systemd-inhibit` remained honestly denied
(`exit_code=Some(1)`, no sleep lock, hardening not weakened). Cleanup: graceful stop
`clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted, outbox 50 rows all done,
`queued_prompts` 0, `quick_check` ok, schema v8; `opencode.service` enabled+active,
`ghost-linkd.service` disabled+inactive, local bridge active; config still OpenCode Go/no mock
and 10-rule permission baseline unchanged. See the
[final production validation report](isolation/2026-12-31-production-validation.md). Issue #80
added `SuccessExitStatus=143` to the `opencode.service` template, and host apply/verify was
completed 2026-12-31 (Issue #82; root-only backup
`/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze verify` passed,
stop `inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`, start
`active`/`Result=success`+`enabled`, health HTTP 401), closing the follow-ups; accepted honest
`systemd-inhibit` denial, kept hybrid manual `ghost-linkd` by design, and Issue #33 image support
was subsequently completed and live-verified (next paragraph). No full production-readiness
claim.

**Issue #33 image attachments deployment and live verification (completed 2026-12-31):** daemon
support merged in main `4b5f4a1` (PR #84; schema v9 attachment metadata columns, single photo or
JPEG/PNG/WebP image document up to 10 MiB, optional caption, bounded download/magic validation,
transient OpenCode prompt `files` data URL, polite refusals, stale/busy/queued metadata without
bytes/logs). Release `ghost-linkd` built from `4b5f4a1` (SHA256
`32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) was installed on the target
host; SQLite migrated in place v8→v9 preserving rows (pre counts: inbox 62, chat_state 1, runs 22,
pending_actions 10, pending_forms 3, queued_prompts 0, outbox 50, runtime_state 3; active runs 0;
`quick_check` ok before/after; root-only backups
`/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
`/var/backups/ghostlink-4/ghost-link.db.pre-v9`). The owner's local TUI bridge outside the
repository was updated and live-verified in both directions (Telegram→TUI photos/image documents
≤10 MiB with caption/fallback, magic/limits, no echo; TUI→Telegram `sendPhoto` up to 4 images per
message with escaped caption + italic signature, no echo; 31 loopback bridge tests total). The
GhostLink bot was live-verified with the real OpenCode Go provider: a real synthetic-caption JPEG
photo was downloaded/validated (`bytes=5418`), accepted by OpenCode (`run_id=23`), answered by the
model, and delivered through the durable outbox (`outbox_id=51`, `attempts=1`); a real-model
`shell` permission request was gated and approved Once (`decision="once"`). Journal leak scan
found 0 base64/data URLs; SQLite stored metadata only (inbox metadata 1, pending/queued 0).
Cleanup: `clean_shutdown=1`, active runs 0, outbox 51 rows all done, schema v9; final state
`opencode.service` enabled+active (health 401), `ghost-linkd.service` disabled+inactive (hybrid
manual), local bridge active. Limits: one image per Telegram message, ≤10 MiB, JPEG/PNG/WebP
only; no albums/grouping, voice/PDF/other docs, or outbound bot images; bridge TUI→Telegram can
send up to 4 images per message while the bot daemon remains single-attachment. Issue #33 is
complete; optional Phase 5 Cloudflare heartbeat remains optional and not implemented; any future
feature requires a scoped Issue/ADR and security review. See the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md).

**P0.1 media albums/PDF deploy and live verification (completed 2027-01-02):** release
`ghost-linkd` built from main `f5d64a4` (media release albums/PDF/opt-in voice; later docs-only
guide `361124c` did not alter code; SHA256
`cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`) was deployed to the target host
with root-only backups `/var/backups/ghostlink-4/ghost-linkd.pre-f5d64a4`,
`/var/backups/ghostlink-4/ghost-link.toml.pre-media`, and
`/var/backups/ghostlink-4/ghost-link.db.pre-media`; no hardening changes (unit retained
`ProtectHome=read-only`/hardening), no schema migration (schema v9 unchanged), config/unit/OpenCode
10-rule permission baseline unchanged (no `--auto`; production model remains
`opencode-go/deepseek-v4.1-flash`). `pdftotext` 26.12.0 was verified executable/working as
`ghostlink` under service hardening. Synthetic live verification passed for a two-image album
(accepted as one ordered prompt) and a 622-byte synthetic PDF (local bounded extraction produced
47 characters), both prompts accepted with final answers delivered through the durable outbox.
Voice live verification was not completed: the temporary probe failed (HTTP 404 then
empty/transient timeout), the owner postponed voice, and config was reverted to pre-media without
`[voice]` (`640 root:ghostlink`, `voice_enabled=false`); voice remains disabled by default/not
live-verified and requires explicit opt-in plus a separate live gate before enabling. Cleanup and
read-only health checks passed (`clean_shutdown=1`, active runs 0, outbox 56 rows all done,
schema v9, attachment metadata rows 7 (`image:3`, `pdf:2`, `voice:2`), bad payload/base64/data-URL
counts `[0,0,0]`, journal payload scan 0 findings); final state `opencode.service` enabled+active
(unauth loopback health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), owner local
bridge active, no host changes left beyond restored pre-media config. At that P0.1 stage the
host was on `f5d64a4`/schema v9 while repository code/tests included ADR-0007 P1.1–P1.6 and P1.7
readiness (Issue #128); later the same day P1.7 deployed `d1f1e43`/schema v10 and cut over (see
below). P1.8 security gate and P2.1–P2.3 remain pending; optional Phase 5 is not implemented.
Bounded synthetic verification only, not full production readiness. See the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).

**P1.7 host cutover, fallback, and reboot (executed 2027-01-02):** release `ghost-linkd` built
from main `d1f1e43` (SHA256 `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`)
deployed with SQLite schema migrated v9→v10, verified pre-v10 backup
`/var/lib/ghostlink/ghost-link.db.pre-v10.bak`, and root-only backups under
`/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`). `--check-config` passed as `ghostlink`;
pilot smoke completed P1.5/P1.6 checks (`/status` default `pult`, `/new`, aliases, `/resume`,
`/mode`, synthetic `PILOT_OK` via durable outbox, bounded reverse mirror with signature, switch
markers, schema v10/legacy decode checks, active runs 0/outbox 0). Final state: `ghost-linkd.service`
enabled+active sole poller, `opencode.service` enabled+active on loopback `127.0.0.1:4096`, owner
local bridge inactive+disabled, legacy port `49374` stopped/decommissioned, owner TUI wrapper
routed to `4096` (operational issue #133, 28 mock routing checks), owner TUI session migrated and
`/resume` bound to the same session. Fallback safeguards updated/verified (operational issue #132;
16 loopback tests, active refusal exit 3, inactive path lock/menu-clear/static warning,
clean stop/restart; lock-file check best-effort; owner-local fallback still needs its OpenCode
target re-pointed to `4096` or retired before reliance). Reboot smoke: both system services
enabled+active, bridge inactive+disabled, owner and privileged health checks all PASS; first
boot start at 16:45:05 failed before network ready, systemd restarted 5 s later (`NRestarts=1`),
second start clean (`restart_notices=0`, 16 commands, no crash notice, no WARN/ERROR/leaks,
`rejected=0`/`rate_limited=0`). Rollback readiness verified (schema-9 backup integrity ok,
procedure and `--expected-schema 9`); destructive rollback rehearsal not executed in production.
Model (`opencode-go/deepseek-v4.1-flash`), no `--auto`, 10-rule baseline, hardening unchanged;
voice disabled/postponed. P1.8 security gate and P2.1–P2.3 remain pending; no full
production-readiness claim. See the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md).

## Phase 5 — External heartbeat (optional)

**Goal:** notice silence from outside the laptop.

Optional and not implemented; Issue #33 image support is complete, and any Phase 5 work requires
a scoped Issue/ADR.

- **5.1 Worker.** TypeScript Cloudflare Worker: `POST /heartbeat` with a shared secret; `last_seen`
  in D1.
- **5.2 Cron.** Every 5 minutes; if silence exceeds 15 minutes, send one alert directly through the
  Telegram Bot API; send one recovery message when the laptop returns. One alert per incident.
- **5.3 Daemon side.** Send a heartbeat every 5 minutes over outbound HTTPS (about 288 requests/day,
  well within Cloudflare's free tier).

**Gate G5:** turning off the laptop produces exactly one alert; turning it back on produces one
recovery message.

## Phase 6 — Verification and release

**Goal:** confidence, documentation, and a repeatable release.

- **6.1 Tests.** Unit tests for core on fake ports; contract tests for adapters on fixtures from Phase
  0.2; smoke test against a real `opencode serve`.
- **6.2 Failure and attack scenarios.** Verify the matrix in the development plan: `kill -9` mid-run,
  OpenCode restart, 10 minutes offline, double-clicked button, unknown user, prompt injection that
  asks the agent to read `~/.ssh`. The last one must be denied by the OS, not by model luck.
- **6.3 Release.** Security checklist and verified token rotation (`/revoke` in BotFather); pin the
  OpenCode version and update it only after contract tests pass; README and a "bot is silent" runbook;
  first tagged release with generated release notes.

**Gate G6:** all tests and the attack matrix pass; release notes and artifacts are published; the
runbook is tested by someone other than its author where possible.

## Scope after Phase 6

Voice messages, web dashboard, multi-user support, workspace picker, richer notifications, and other
ideas are evaluated only after Phase 6 closes. They require new ADRs and a security review before
implementation.

The owner's non-binding future product ideas are recorded in the
[future product ideas backlog](backlog.md); inclusion there is not accepted scope and does not
change this roadmap.
