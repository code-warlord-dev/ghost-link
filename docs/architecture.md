# Architecture

> **Status:** target design, pre-alpha. The daemon runtime now has configuration, redacted logging,
> the Telegram Bot API adapter, SQLite schema v10 persistence in repository code (`inbox`,
> `chat_state` with selected trusted project, `runs`, `pending_actions`, `pending_forms`,
> `queued_prompts`, `outbox`, `runtime_state`, nullable attachment metadata columns on `inbox`,
> `pending_actions`, and `queued_prompts`, and schema v10 metadata-only `chat_settings`,
> `session_aliases`, and `bridge_cursors`), a single-instance
> lock, and concurrent Telegram long polling plus OpenCode SSE subscription with
> reconnect/reconciliation for `/new`, `/projects`, `/project <name>`, `/sessions`,
> `/resume <alias|session-id>`, `/alias <name> [session-id]`, `/aliases`, `/unalias <name>`,
> `/models`, `/model <provider/model[#variant]>`, `/variant <name>`,
> text, single-image, multi-image album, single PDF document, and opt-in voice message prompts
> (photos and JPEG/PNG/WebP image documents up to 10 MiB each; albums up to 10 items / 30 MiB
> total via `media_group_id` collection; single `application/pdf` documents up to 10 MiB with
> bounded local `pdftotext` extraction; single Ogg/Opus `voice` messages up to 10 MiB and 1–300 s
> transcribed only when `[voice] transcription_model` is explicitly configured, with trimmed
> ≤20,000-character transient transcript; optional captions; safe metadata persisted, raw
> bytes/base64/extracted text/transcripts transient only), `/status`,
> `/cancel` (`/stop`), busy-session Queue /
> Interrupt-and-send buttons, one-time TTL pending actions, local queued prompts, final answer
> delivery with safe Markdown→Telegram HTML, plain fallback, UTF-16 splitting, and document
> delivery for long output, OpenCode permission confirmations with full content/document fallback,
> Always-rule preview, session-wide reject sibling cleanup, expiry auto-deny, and stale keyboard
> removal, OpenCode form/question handling with escaped HTML/document fallback, option buttons,
> multi-field durable state, free-text answers, Cancel, expiry cancellation, and settlement-event
> cleanup, and trusted project/session/model context with config-only project selection,
> project-scoped session listing/resume and model catalog/selection including catalog variants,
> and richer `/status` context with project/session/model/pending counts, Phase 4.1 throttled
> ephemeral streaming drafts
> (`sendMessageDraft` private chats only, with native Stop flags) and short sanitized tool-call
> status lines, Phase 3.3 native draft Stop handling (`stopped_message_generation` allowlisted
> private-chat admission and one-shot interrupt), and Phase
> 4.2 durable Telegram outbox delivery for replies, notices, and final answers with `retry_after`
> handling on HTTP 429, bounded retry backoff for network/5xx failures, startup recovery, and
> payload scrubbing, Phase 4.3a stale-message confirmation (`Send anyway` / `Discard`, full
> content before buttons, one-time TTL pending actions, long-content documents) plus >24-hour
> offline gap reporting through the outbox with durable `runtime_state` polling markers, and
> Phase 4.3.1 open-confirmation reconciliation with OpenCode (startup/SSE-reconnect reads of
> pending permissions/forms, server-pending UI recovery, stale local confirmation cleanup,
> fail-safe reads; mock-tested), and Phase 4.4 laptop/systemd operations (minimal `sd_notify`
> `READY=1`/`STOPPING=1`/watchdog pings, graceful SIGTERM/SIGINT shutdown, best-effort
> `systemd-inhibit` sleep lock during active runs, clean-shutdown marker with a deduplicated
> content-free restart-after-crash outbox notice, and `Type=notify`/`WatchdogSec=60` unit
> templates; mock-tested; live Gate G4 verification completed 2026-12-31, including an honest
> `systemd-inhibit` denial under the hardened service user). **Current target-host state after the
> P1.7 cutover on 2027-01-02:** release `ghost-linkd` built from main `d1f1e43` (binary SHA256
> `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`), SQLite schema v10 migrated
> from v9 with verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`;
> `ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active on loopback
> `127.0.0.1:4096`, owner local `ghostlink-telegram-bridge.service` inactive+disabled (guarded
> emergency-only fallback, no autostart), legacy user-local OpenCode port `49374`
> stopped/decommissioned, owner TUI wrapper outside this repository routed to `4096`, owner TUI
> session migrated and `/resume` bound to the same session (mode default `pult`). P1.5/P1.6 manual
> smoke completed in the P1.7 pilot; report:
> [P1.7 host cutover/reboot](isolation/2027-01-02-p17-cutover-reboot.md). P1.8 security gate and
> P2.1–P2.3 remain pending; voice disabled/postponed (no `[voice]`), model
> `opencode-go/deepseek-v4.1-flash` unchanged, no `--auto`, 10-rule baseline and hardening
> unchanged. On 2026-12-31 the production
> configuration was applied (Issue #74): `/etc/opencode/opencode.json` uses the built-in OpenCode
> Go model `opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule
> permission baseline unchanged; the provider OAuth credential lives in the agent-owned OpenCode
> data store; 8 trusted projects (7 from the owner's projects root plus the existing test project)
> are configured with ACLs and scoped git `safe.directory` entries; and enablement at that time
> was hybrid (historical; superseded by the P1.7 cutover: `opencode.service` enabled+active,
> `ghost-linkd.service` enabled+active sole poller, owner local bridge inactive+disabled) —
> `opencode.service` is enabled at boot and active while `ghost-linkd.service` remained disabled
> and inactive for manual starts with the local Telegram TUI bridge active and owning the bot by
> default. The 2026-12-31 final production validation (earlier state; later updated the same day
> to `4b5f4a1`/schema v9) then deployed the release `ghost-linkd` from
> main `53d9304` (SHA256
> `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`) with real OpenCode Go and
> passed `/variant`, `/models` (42 models), a synthetic prompt (`GHOSTLINK_REAL_OK`), and a real
> permission Once flow with outbox final delivery; startup validation also required switching the
> installed unit to `ProtectHome=read-only` (all other hardening lines unchanged; `/home` remains
> non-writable and OS permissions/ACLs protect owner home/SSH/non-trusted files). After cleanup
> `opencode.service` is enabled and active, `ghost-linkd.service` is disabled and inactive, and
> the local bridge is active. Issue #80 added `SuccessExitStatus=143` to the `opencode.service`
> template; the target host's installed unit was updated and verified on 2026-12-31 (Issue #82;
> root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze
> verify` passed, requested stop ended `inactive`/`Result=success`/`ExecMainStatus=143` without
> `reset-failed`, start returned `active`/`Result=success` and `enabled`, unauthenticated
> `127.0.0.1:4096/api/info` returned HTTP 401), closing the Issue #80 follow-ups. The
> `systemd-inhibit` honest-denial policy is accepted (no broad polkit exception; any future narrow
> change needs security review and live verification); at that time hybrid manual `ghost-linkd`
> remained (superseded by P1.7 cutover).
> Issue #33 incoming image attachment support (§5.12) was deployed to the target host from main
> `4b5f4a1` (SHA256
> `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) with SQLite schema v9
> (v8→v9 migration preserving rows; root-only backups
> `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
> `/var/backups/ghostlink-4/ghost-link.db.pre-v9`) and live-verified on 2026-12-31 in both the
> owner's local TUI bridge (images both directions, no echo, 31 loopback tests) and the GhostLink
> bot (real OpenCode Go photo prompt through the durable outbox plus real permission Once;
> metadata-only SQLite/logs). Limits: one image per Telegram message up to 10 MiB, JPEG/PNG/WebP
> only; no album grouping, voice/PDF/other documents, or outbound bot images. Issue #33 is
> complete; optional Phase 5 heartbeat remains optional/not implemented. See the
> [production configuration report](isolation/2026-12-31-production-configuration.md), the
> [final production validation report](isolation/2026-12-31-production-validation.md), and the
> [image attachments live report](isolation/2026-12-31-image-attachments-live.md). Issue #93
> multi-image albums and Issue #94 single PDF documents were deployed and live-verified on the
> target host under P0.1 (2027-01-02, release `f5d64a4`/schema v9; synthetic two-image album and
> 622-byte PDF/47 extracted chars via durable outbox, `pdftotext` 26.12.0 verified as `ghostlink`;
> see the [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md)),
> while PDF extraction requires `poppler-utils` (`pdftotext`) on deployment hosts; Issue #95
> opt-in voice transcription is implemented in repository code/tests and deployed in that release
> with `[voice] transcription_model`, location-scoped audio-capable catalog validation,
> experimental transcription endpoint bounds, transient transcript, and schema v9 unchanged, but
> remains disabled by default and not live-verified (P0.1 temporary probe failed, owner postponed
> voice, config reverted to pre-media without `[voice]`). Issue #109 adds the schema v10
> store state scaffolding (`chat_settings`, `session_aliases`, `bridge_cursors`), transactional
> v9→v10 migration with mandatory verified pre-v10 backup and post-migration integrity/row/legacy
> attachment checks, and health-check default schema 10 with `--expected-schema 9` rollback
> support; ingress rate limits (Issue #117, invariant I15, §5.15) and the scoped command-menu
> lifecycle (Issue #119, §5.16) are implemented in repository code/tests and deployed with `[rate_limits]`
> config, in-memory bounded token buckets, and scoped `setMyCommands`/`deleteMyCommands`;
> pult/bridge modes (Issue #121, P1.4, §5.17) add per-chat `/mode`, bridge no-session guidance,
> the daemon pipeline with the transient `└─ Отправлено из Telegram` marker in both modes, outbox
> final answers, live `/status`/`/help` mode/binding/mirror fields, and `/mode` in the scoped menu,
> while full-session TUI/GUI↔Telegram mirror (Issues #123/#136, P1.5 + ADR-0008, §5.18) adds
> `[bridge]` config, session-aware `bridge_cursors`, `sendPhoto`, OpenCode message files,
> user/assistant mirroring with distinct signatures, bounded pagination/origin dedupe, and
> pause/resume handling in both modes. Session aliases and durable switch markers (Issue #125, P1.6, §5.19) add
> strict `/alias`/`/aliases`/`/unalias` parsing, `/resume <alias|session-id>` resolution, alias/short
> safe labels in `/sessions`/`/status`/`/help`, exact trusted-project session validation before
> alias save/resume, and one informational switch marker through the durable outbox for successful
> `/project`, `/resume`, `/new`/auto-session, and actual `/mode` changes. P1.7 host execution
> completed on 2027-01-02 (release `d1f1e43`/schema v10; cutover, fallback safeguards/smoke,
> reboot health checks PASS): `ghost-linkd.service` enabled+active sole poller,
> `opencode.service` enabled+active, owner local bridge inactive+disabled, legacy port `49374`
> retired, owner TUI routed to `4096`; P1.5 manual smoke and P1.6 pilot completed. See the
> [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md). P1.8 security gate
> and P2.1–P2.3 remain pending; voice stays disabled/postponed, model
> (`opencode-go/deepseek-v4.1-flash`) and hardening unchanged. Historical sections below that
> mention schema v9 describe earlier releases; both repository and target-host schema are v10. No
> full production-readiness claim. `ghost-link-core`
> has the pure run state machine and callback/command ingress rules, and the
> `ghost-link-opencode` HTTP/SSE adapter with session/model read, pending permission/form read,
> and model-selection methods is fixture/mock-tested. Phase 0 is
> complete (Gate G0 closed 2026-12-29): all Phase 0 planning decisions D1–D4 are accepted and
> recorded in [the ADR index](adr/README.md):
> [ADR-0002](adr/0002-toolchain-and-dependency-policy.md) (D4),
> [ADR-0003](adr/0003-build-custom-rust-daemon.md) (D1),
> [ADR-0004](adr/0004-direct-opencode-api-backend.md) (D2), and
> [ADR-0005](adr/0005-telegram-long-polling-transport.md) (D3). The
> [OpenCode 2.7.0 API spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md) verified the backend
> contract and key permission behaviors (caveats in the spike report and
> [Security model](security.md#6-opencode-permission-baseline)). The Russian
> [source planning notes](README.md#source-planning-notes-russian) remain available for context; this
> document and the ADRs prevail.

## 1. Goals

- Let the owner control a coding agent running on their own laptop from Telegram: send prompts,
  follow progress, answer questions, approve privileged actions, and cancel work.
- Keep the laptop free of inbound ports. The default transport uses outbound requests only.
- Treat the local agent as privileged software: require explicit consent for edits and shell
  commands, isolate it with OS users and permissions, and keep secrets out of its reach.
- Survive real laptop conditions: sleep, network loss, daemon restarts, OpenCode restarts, and
  Telegram rate limits, without silently duplicating or replaying prompts.
- Keep the domain core independent of Telegram, OpenCode, and SQLite so it can be tested with fakes.

## 2. Non-goals for the MVP

- Multi-user or multi-tenant hosting; GhostLink is a personal remote control for one owner (or a
  small explicit allowlist).
- Outbound bot voice/audio/PDF/album attachments, a local speech-to-text engine, a web dashboard, or a browser chat UI.
- Managing the model runtime or replacing OpenCode's TUI/server.
- Arbitrary tool orchestration outside OpenCode sessions.
- A Cloudflare Worker webhook relay as the primary transport.

These may be reconsidered only after Phase 6.

## 3. Constraints and assumptions

- **The laptop is the runtime.** It may sleep, lose connectivity, or shut down. Telegram retains
  undelivered updates for up to 24 hours, but GhostLink must not execute stale commands blindly.
- **The agent is privileged.** OpenCode can read and edit files and run shell commands. A prompt
  injection in a repository or web page must hit an OS boundary, not just a model instruction.
- **Telegram authenticity is not authorization.** A valid webhook or update only proves Telegram
  sent it. Access control is the numeric `from.id` allowlist, and only personal chats are accepted.
- **OpenCode V2 is young.** Its API and event stream may change. Pin the server version, keep the
  adapter thin, and protect it with contract tests and sanitized fixtures.
- **Local inference may not be practical.** On small GPUs a cloud model provider is likely; the
  agent process and files remain local while code fragments may leave the machine. This is a
  deployment choice, not an architectural requirement.

## 4. System context

```text
Telegram (owner's phone)
      ▲
      │ outbound only: getUpdates / sendMessage / sendMessageDraft / sendDocument
┌─────┴────────────────────── laptop ────────────────────────────┐
│ ghost-linkd                                  [service OS user] │
│   tg transport ──▶ core ──▶ opencode backend ──▶ SQLite store  │
│                      │                                         │
│                      └── pending actions, run state, outbox    │
│                              │ 127.0.0.1 + HTTP Basic auth     │
│                       opencode serve             [agent user]  │
└──────┬─────────────────────────────────────────────────────────┘
       │ optional: heartbeat every 5 minutes (Phase 5)
       ▼
Cloudflare Worker + Cron + D1 ──▶ Telegram alert on silence / recovery
```

### Components

| Component | Responsibility |
| --- | --- |
| `ghost-linkd` | Binary that assembles configuration, logging, store, transport, and backend; owns lifecycle and recovery. |
| `core` | Domain types, run state machine, confirmation policy, command handling, and ports (`ChatTransport`, `AgentBackend`, `Store`). |
| `tg` | Telegram Bot API adapter: long polling, allowlist gate, inbox hand-off, message rendering, inline keyboards, outbox. |
| `opencode` | OpenCode adapter: HTTP client with Basic auth, session/prompt calls, SSE subscription, permission and question responses, interrupts. |
| `store` | SQLite persistence and migrations for chat state, inbox, runs, pending actions, and outbox. |
| Heartbeat worker (optional) | Cloudflare Worker with Cron and D1 that records `last_seen` and alerts on silence. Not on the message path. |

### Workspace layout

The crates are in place as skeletons since Phase 1.1 (root `Cargo.toml`, edition 2024,
`resolver = "3"`) and are filled in by later phases.

| Crate or binary | Role |
| --- | --- |
| `ghost-link-core` | Domain model, ports, state machine, pure logic with no I/O. |
| `ghost-link-tg` | Telegram transport adapter. |
| `ghost-link-opencode` | OpenCode backend adapter. |
| `ghost-link-store` | SQLite store and migrations. |
| `ghost-linkd` | Composition root, configuration, entrypoint. |

## 5. Key flows

### 5.1 Prompt from Telegram

1. `ghost-linkd` calls `getUpdates` over outbound HTTPS; webhooks are disabled at startup because
   long polling and webhooks are mutually exclusive.
2. Every update is checked against the allowlist by numeric `from.id` and must come from a personal
   chat. Anything else is dropped before command parsing; logs never contain message text. Callback
   queries pass callback admission after the same owner/private checks and rate limiting before any
   dialogue handling, pending-action consumption, or answer.
3. Admitted messages check for an existing `update_id` in `inbox` first: duplicates are
   acknowledged and ignored without consuming rate-limit tokens. New messages then pass the
   in-memory ingress rate limiter (I15, §5.15) after admission/duplicate check and before inbox
   insertion, parsing, backend calls, or Telegram actions. Over-limit messages, album items, and
   callbacks are acknowledged (offset advances) and dropped without inbox rows or actions; at most
   one static content-free warning per chat per 60 s is sent best-effort for message/emergency
   drops, and warning send failures do not fail the poll loop. Album items reserve one Message token
   per `(chat_id, media_group_id)` on the first item and covered members consume no extra tokens; a
   denied group is dropped without partial inbox rows. `/cancel` and `/stop` (including optional
   valid `@bot` suffix) use the independent Emergency bucket before general command parsing.
4. Allowed messages are written to `inbox` with their unique `update_id`. Only then is the
   Telegram offset confirmed, and only then is the update dispatched. An admitted message whose
   `message.date` is older than `timeouts.stale_message_secs` is not parsed or executed: it goes to
   the stale-message confirmation flow (§5.9) before any command, form, busy, or prompt handling.
5. `core` resolves the chat's selected trusted project name (or the first sorted default) and
   session from `chat_state`; the selected model and optional variant live in OpenCode session
   state (`/model` and `/variant` update them), and only trusted config paths are handed to
   OpenCode.
6. If a run is already active for the session, the user is offered **Queue** or **Interrupt and send**
   buttons; the core never starts a second concurrent run for the session.
7. Otherwise a run is persisted as `Running` and the prompt is sent to the OpenCode session.
8. While the run is active, OpenCode streaming text/tool events update a throttled ephemeral
   Telegram draft preview (Phase 4.1, §5.5). Large diffs, logs, and final answers above the
   document threshold are sent as documents.
9. On successful completion the final answer is enqueued in the durable outbox as deduplicated
   rows (safe HTML chunks with plain fallbacks, or a Markdown document for very long answers).
   Pending draft updates are aborted first. The run moves to `Done` only after every final-answer
   row is accepted by Telegram (or its fallback chunks are accepted), then permission/form UI is
   cleared and the next queued prompt may start. Failed/aborted runs enqueue a terminal notice and
   move to `Failed`/`Aborted`; any next queued prompt starts after that notice reaches a terminal
   state.

Phase 2.3c implements steps 1–9 for text commands and prompts (and Issues #33/#93/#94 extend the
same prompt path to single incoming images, multi-image media-group albums, and single PDF
documents with bounded local extraction and optional captions, §5.12–§5.13, while bypassing
free-text form routing), including busy-session inline
buttons (Queue / Interrupt and send) backed by one-time TTL `pending_actions`, separate callback
ingress admission, and a local per-session `queued_prompts` queue. Callback updates are deliberately
not inserted into `inbox` (which stores message text); the atomic pending-action take is their
one-time, user/chat-bound guard. `/cancel` (`/stop`) interrupts the active run and clears queued
prompts on success. Phase 2.4 implements the final-answer output pipeline: control and static replies
remain plain; agent answers are split from Markdown source into chunks of at most 4000 UTF-16 code
units (preferring paragraph, line, and space boundaries, and closing/reopening fenced code blocks
across chunks), converted chunk by chunk into Telegram's supported HTML subset, and sent with
`parse_mode=HTML`. If Telegram rejects a formatted chunk with a 400 parse/entity/tag error, that
chunk and the remaining chunks are sent once as plain text without retrying HTML. Answers over
12,000 UTF-16 units are sent as `ghostlink-response.md` with a short caption; transient upload
failures retry through the outbox, while a permanent upload rejection falls back to chunked
formatting. Phase
3.1 implements the permission confirmation flow in §5.2, form handling in §5.3, Phase 3.4a–3.4b
implement trusted project/session/model context in §5.4, Phase 4.1 implements streaming drafts in
§5.5, and Phase 4.2 implements durable outbox delivery in §5.8.

### 5.2 Agent permission request

1. The OpenCode event stream emits a permission request containing the action, command, working
   directory, and enough context to judge it.
2. `core` creates a row in `pending_actions` with a short random key, type, request ID, and expiry.
   Callback data carries only that short key because Telegram limits `callback_data` to 64 bytes.
3. The Telegram adapter sends the full command, directory, and options (Once / Always / Deny). If the
   content is too long for one message, it is sent as a file first; action buttons appear only after
   the full content is visible.
4. A callback is accepted only from an allowlisted user, only for a pending, unexpired action, and
   only once. "Always" requires showing which rule would be saved before confirmation.
5. The decision is sent to OpenCode exactly once. After expiry the action is denied and the buttons
   are removed or marked expired.

Phase 3.1 implements this flow with `pending_actions` kinds `permission_choice` and
`permission_always_confirm`, compact callback data `po:<key>` (Once), `pa:<key>` (Always preview),
`pd:<key>` (Deny), `ya:<key>` (Confirm always), and `yn:<key>` (Deny confirmation), bound to the
chat owner/chat and TTL `timeouts.confirmation_ttl_secs`. `permission.asked` is handled only for a
session with an active GhostLink run; duplicate request IDs are ignored via the store. The HTML
message shows action, directory, all resources (full `resources[0]`), `save[]`, and metadata with
untrusted text escaped; content over 3500 UTF-16 units is sent as `permission-request-<short>.txt`
before the buttons. If document or button delivery fails, no approval buttons are shown and the
request is denied fail-closed with a notice. Always consumes the initial action and opens a fresh
confirmation action showing the exact `save[]` rule (as `Always allow: <action> <resource>`, or a
`permission-rule-<short>.txt` document when long) before calling `reply_permission(always)`.
Reject (Deny or confirmation Deny) sends `reply_permission(reject)` once, invalidates sibling
permission actions in the session, and removes stale keyboards best-effort via
`editMessageReplyMarkup`. Background expiry tasks sleep until `expires_at`, atomically claim the
expired action and its session siblings in one store transaction, send `reply_permission(reject)`
once, remove keyboards, and notify the chat that the request expired and was denied. A
`permission.replied` event invalidates matching local actions (all session permission actions for
`reject`) and removes keyboards without sending another decision; reconciliation resumes expiry
for persisted permission actions and finalizing a run clears its permission UI. Forms are handled
by the flow in §5.3.

Phase 4.3.1 reconciles open confirmations on daemon startup and every SSE reconnect (details in
§5.10). For each relevant safe-ID session (active runs, unconsumed local permission actions, or
active local forms; deduplicated and bounded to 64 sessions per pass), the daemon reads
`GET /api/session/{id}/permission` once with no retry. If that read and the matching form read
both succeed, locally unconsumed permission actions whose request IDs are absent from the server
pending list are atomically consumed per session/kind, their expiry tasks are aborted, and their
stale keyboards are removed best-effort without any `reply_permission` call. Server-pending
request IDs unknown locally go through the same normal confirmation flow as `permission.asked`
(active-run owner/positive private chat required, escaped full action/resources/save/metadata,
document before buttons when long, TTL actions, expiry tasks, fail-closed reject on delivery
failure). Request IDs already seen locally (including consumed actions whose reply failed) are
never re-shown or resubmitted automatically. Locally active requests still reported pending
server-side keep their existing action, keyboard, and expiry; no duplicate UI or decision is
created. If either read fails or is malformed, the session fails safe: local actions/UI stay
untouched and only static IDs/kinds/statuses are logged; other sessions still reconcile.

The [OpenCode 2.7.0 API spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md) verified key
permission behavior behind the baseline in
[Security model](security.md#6-opencode-permission-baseline): `opencode_api` supports
`allow`/`ask`/`deny` and `opencode://` blocks permission self-approval; `execute` is a Code Mode
action-name gate documented from source and default behavior (end-to-end deny still to verify in
Phase 1.2); `external_directory` is enforced for file tools but not for arbitrary shell file
arguments; the full shell command is in `resources[0]` and the "Always" pattern is in `save[0]`;
`reject` cancels every pending permission in the session, and `always` saves a project-scoped rule.
The confirmation UI and state must reflect those effects. See
[ADR-0004](adr/0004-direct-opencode-api-backend.md).

### 5.3 Agent questions (forms)

1. OpenCode emits `form.created` with a form ID, session ID, title, and fields (each with key,
   title, optional description, type, options, and a `custom` flag). It is handled only when the
   session has an active GhostLink run; duplicate form IDs and forms without an active run are
   ignored.
2. The daemon durably stores the form and its first-field pending action in SQLite (`pending_forms`
   plus a kind-checked `pending_actions` row of kind `form_choice`, bound to `from.id`/chat/session/
   form and TTL `timeouts.confirmation_ttl_secs`). The full form content is rendered as escaped
   Telegram HTML; if it exceeds the 3500 UTF-16 unit safe budget, it is sent as a
   `form-request-<short>.txt` document before any answer controls. If the document or controls
   cannot be delivered, no answer buttons are shown, the form is cancelled fail-safe with one
   `cancel_form` call, and the chat is notified.
3. Option fields show one compact `fo:<key>:<index>` button per option plus a Cancel button
   (`fc:<key>`); free-text fields show the free-text hint and Cancel. Callbacks require ingress
   allowlist/private-chat admission plus atomic store validation of kind, user, chat, session,
   form, TTL, option index, and one-time consumption. A non-final answer advances the form,
   removes the old keyboard best-effort, and sends a fresh next-field prompt/keyboard with a new
   action; the final answer stores the complete map and calls `reply_form` once.
4. While the current field accepts free text (`custom: true` or no options), the owner's next
   plain-text message (not a slash command) is routed as the answer instead of becoming a prompt or
   busy choice; option-only fields reply with a reminder and leave the action untouched. Text
   answers are stored durably only while the form is active and cleared on submit/cancel/expiry.
5. Cancel and TTL expiry atomically claim the form and all its actions before calling
   `cancel_form` once (Cancel uses `Cancelled from Telegram`); no automatic retry occurs. Expiry
   tasks mirror permissions (`AbortHandle` map); reconciliation resumes undelivered persisted
   prompts, expires/cancels persisted forms, and cleans forms left in `submitting` without
   resubmitting answers. `form.replied` and `form.cancelled` events invalidate local state and
   remove stale keyboards without any backend call. Terminal run finalization (`Done`/`Failed`/
   `Aborted`) clears session form UI/keyboards consistently with permissions.

Phase 4.3.1 applies the same startup/SSE-reconnect reconciliation to forms (details in §5.10).
`GET /api/session/{id}/form` returns the session's pending `Form.Info` entries; an absent state
is treated as pending while a present non-`pending` state is not pending. Local active forms
absent from the server pending set are atomically invalidated to `cancelled` (content scrubbed,
their form actions consumed, expiry tasks aborted, stale keyboards removed best-effort) without
any `cancel_form` call. Server-pending forms unknown locally go through the normal form-creation
flow (active-run owner/private chat, escaped full overview/field prompt, document before
controls, TTL action/expiry, fail-safe `cancel_form` on delivery failure). Existing active
forms keep their stored `current_field`, answers, action key, and keyboard; locally `submitting`
forms still go through the existing cleanup-without-resubmission path, and terminal or known
local forms with the same ID are never recreated or re-shown. Failed or malformed server reads
leave local forms untouched (fail-safe) and never trigger a cancel or answer.

### 5.4 Trusted projects, sessions, and models (work context)

1. Projects come only from the trusted `[projects]` config map (`name -> absolute directory`).
   `chat_state.project_name` stores the selected project **name** (schema v6), never a Telegram-
   supplied path. If no selection is stored, the default is the first sorted project name; if a
   stored name is no longer in configuration, the daemon falls back to the default and repairs
   `chat_state` (clearing an idle session mapping).
2. `/projects` lists only trusted project names in sorted order and marks the current selection.
   `/project <name>` validates the argument syntax and looks the name up in the config map only;
   path-like or unknown arguments receive a safe reply pointing to `/projects` without echoing raw
   paths. Switching to a different project is blocked while the current session has an active run,
   and atomically stores the new project name while clearing the session mapping; no OpenCode
   session is created until `/new` or a prompt. Selecting the current project is a no-op.
3. `/new` and plain-text auto-create call `POST /api/session` with
   `location: {directory: <trusted project path>}` for the selected project and store the returned
   session ID. The configured absolute path string is passed as-is and is never canonicalized.
4. `/sessions` calls `GET /api/session` with the exact trusted absolute path (URL query-encoded),
   a bounded recent limit (`limit=10`, `order=desc`, `parentID=null`), checks returned IDs, and
   filters out any session whose present `location.directory` differs from the trusted path; a
   missing location is shown because the query is already directory-filtered. Rendered titles are
   whitespace-collapsed, control-stripped, and truncated; contents/paths are never logged.
5. `/resume <session-id>` validates the safe session-ID segment, is blocked while the current
   session has an active run, fetches `GET /api/session/{id}`, and requires an exact match between
   `session.location.directory` and the current trusted project path (a missing or mismatched
   location is refused). It also requires the target to be idle: a target listed by
   `GET /api/session/active` or with a local active run is refused, and failure to verify active
   state fails closed. On success it stores only the verified session ID mapping; it never creates
   a session, sends a prompt, or retries automatically.
6. `/status` keeps backend health/version or offline and active-run state and adds the current
   project name (never a path), current session ID (or none), a `Model:` line
   (`providerID/modelID` with optional `#variant`, `none` when no model/session is reported, or
   `unavailable` when the lookup fails, the model data is invalid, or OpenCode is offline), and
   per-chat counts of pending permission confirmations and active forms. Offline status does not
   make an extra session lookup, and failures in the model line or store do not drop the other
   lines; model paths/values are never logged.
7. `/models` resolves the current trusted project and calls
   `GET /api/model?location[directory]=<trusted path>&types=chat` once (no retry; directory
   scrubbed from errors). Returned catalog IDs/provider IDs must be safe and bounded. Optional
   catalog `variants` entries are parsed tolerantly into validated, deduplicated variant IDs
   (bounded, in catalog order); malformed entries and unrelated metadata are ignored without
   failing catalog listing. The reply lists only enabled (`enabled != false`) chat models,
   deduplicated and sorted by provider ID then model ID, with sanitized/truncated display names
   and at most 30 lines plus a count/hint when truncated. When the current session belongs to the
   project and its session lookup succeeds, the matching model is marked `(current)`. Listing is
   read-only and allowed during an active run; empty catalogs and backend errors get concise static
   replies.
8. `/model <provider/model[#variant]>` accepts the validated `provider/model` syntax with an
   optional single `#variant` suffix (provider IDs are bounded ASCII letters/digits/`.`, `_`, `-`;
   model IDs also allow `/`, `:`, `@`, splitting at the first `/`; variants are 1–64 ASCII
   letters/digits/`.`, `_`, `-`; the whole argument including variant is bounded by 256
   characters). It requires a current trusted project and stored session mapping, blocks while the
   current session has an active run, fetches `GET /api/session/{id}` and requires an exact match
   between the session location and the trusted project path (missing/mismatched location fails
   closed), then fetches the project catalog and requires an exact match on enabled `providerID` +
   `modelID`. A plain reference selects no variant (keeping existing behavior); `#default` resets
   the variant to none; a named variant must be advertised by the selected catalog model, otherwise
   it is refused with a static reply listing the bounded, sorted available variants (when any) and
   no backend write. On success it calls `POST /api/session/{id}/model` once with
   `{"model":{"id":<modelID>,"providerID":<providerID>}}` or with an added `"variant":<name>` when
   a named variant is selected, omitting `variant` for plain/default, expecting `204`; errors and
   validation failures get static replies and are never retried automatically. The success reply
   includes `#variant`/`#default` only when a suffix was requested.
9. `/variant <name>` accepts a validated variant name (`default` resets the variant). It requires
   a current trusted project and stored session mapping, blocks while the current session has an
   active run, validates the stored session ID and fetches `GET /api/session/{id}` (404 and lookup
   failure get static replies), and requires an exact session-location match with the trusted
   project path. The session must have a selected model with a valid provider ID, model ID, and
   optional valid variant; missing/invalid selection gets a static no-model reply without listing
   the catalog. It then fetches the enabled project catalog once and requires the selected
   provider/model to exist there (otherwise a static unavailable-model reply). `default` resets the
   variant to none; a named variant must match a validated advertised catalog variant for that
   model, otherwise it is refused with a static reply listing the bounded, sorted available
   variants (or a static no-variants reply when the model advertises none) and no backend write.
   On success it calls `POST /api/session/{id}/model` once with the same `providerID`/`modelID` and
   the selected variant (or omits `variant` for `default`), expecting `204`, then replies
   `Variant selected for the current session: <provider>/<model>#<name>.`; logs are static and
   never include the raw argument, and errors are never retried automatically. No model or variant
   state is written to SQLite: it lives in the OpenCode session, so the schema stays v8 and
   `/status` reads it back via `GET /api/session/{id}`.
10. Confirmation reconciliation (Phase 4.3.1) reuses only already-stored session mapping IDs and
   active-run session IDs, validates every ID as a safe path segment before building
   `/api/session/{id}/permission` or `/api/session/{id}/form` paths, and never sends project
   paths, raw user arguments, or model data on these reads. It does not change project selection,
   session mapping, or model selection; `/status` pending counts reflect the reconciled local
   actions/forms.

### 5.5 Streaming drafts

1. The OpenCode SSE loop decodes `session.text.started`/`delta`/`ended` and `session.tool.*`
   events tolerantly without logging payloads. Only events whose `sessionID` maps to the single
   active GhostLink run for that session produce drafts; malformed, unknown, duplicate, stale, and
   unrelated-session events are ignored at debug level without content.
2. A per-run draft controller accumulates assistant text parts (authoritative `ended` text replaces
   deltas; late deltas after `ended` are ignored), remembers bounded tool call IDs/names, and
   renders a preview with an optional short tool line (`Tool: <name> — running/completed/failed`,
   or a generic `Tool — <status>` line when no safe ASCII identifier name is available). Raw tool
   JSON, inputs, arguments, commands, progress details, and error messages are never decoded into
   the preview. Preview control characters are flattened and the result is truncated on a Unicode
   scalar boundary to at most 4096 UTF-16 code units with an ellipsis.
3. A single background sender task per active run reads the latest preview, sends only when the
   visible preview changed since the last attempt, coalesces intermediate updates, and enforces a
   minimum one-second interval between `sendMessageDraft` attempts (production default 1 second,
   configurable in tests). There is no unbounded send queue; pending state is only the latest
   controller snapshot. Drafts send `can_stop: true` and `keep_on_stop: true` so Telegram shows a
   Stop button and keeps the draft visible when pressed, use the positive run ID as a distinct
   positive `draft_id`, and only target the run owner's positive private chat. Send failures are
   logged with static error kind/code only and never fail SSE handling, polling, or final delivery.
4. Drafts are ephemeral and exist only in memory (never written to SQLite, never logged). Pending
   drafts are aborted and awaited before a terminal run's final answer/notice, on `/cancel`,
   native draft Stop, or successful interrupt requests, before the next queued run starts, and
   stale streaming state is dropped during reconciliation. Once drafts are stopped for a run they
   are suppressed for that run ID until it is terminal, so late streaming events cannot respawn a
   draft after a stop or finalization. The final answer invariant is unchanged:
   `sendMessageDraft` is never a final answer; every completed run still delivers through normal
   `sendMessage` (safe HTML/plain fallback, chunks) or `sendDocument` via the durable outbox
   final-answer rows from `send_assistant_answer` (§5.8). Permission and form UI messages remain
   separate direct messages.
5. **Native draft Stop (Phase 3.3).** Telegram's `stopped_message_generation` update carries
   `chat`, optional `message_thread_id`, and `draft_id`, but **no `from.id`**. The Telegram adapter
   parses it into a typed update with identifiers and chat kind only (no raw payload, extra fields
   ignored; malformed/missing fields stay absent or become `Unsupported`). Pure ingress admission
   requires a positive numeric private `chat.id` present in the allowlist and a positive
   `draft_id`; strangers, groups, supergroups, channels, missing/non-positive chat or draft IDs,
   and invalid chat types are rejected silently before any handler or backend call. Rejected
   updates advance the polling offset and increment the rejected count; `stopped_message_generation`
   updates are never written to `inbox`. An admitted stop is handled by
   `Dialogue::handle_stopped_generation(chat_id, draft_id)` before the offset is acknowledged and
   increments `PollReport.stopped`. Only an active run whose `id == draft_id` and whose
   `run.chat_id == chat_id` is eligible; unknown, inactive, and wrong-chat IDs are ignored. An
   atomic per-run native-stop claim allows at most one OpenCode interrupt call
   (`POST /api/session/{id}/interrupt?resume=false`) per run; duplicate or replayed stops do
   nothing. The handler stops and suppresses drafts for that run, marks the session canceling
   while awaiting the single interrupt request, and on success clears queued prompts for the
   session (aligned with `/cancel`) without sending an immediate chat reply or callback answer;
   the usual terminal `RUN_ABORTED_NOTICE` and cleanup still come from the interrupted SSE event
   or reconciliation. On interrupt failure the handler logs only identifiers and static error
   kind/status, leaves the run and queue unchanged, keeps drafts suppressed, enqueues one static
   informational notice through the durable outbox, and never retries automatically; duplicate
   stops cannot trigger another interrupt or notice. Schema stays v8; the interrupt decision is
   interactive/direct and never queued in the outbox.

### 5.6 Cancellation

`/cancel` (with `/stop` as an alias) requests interruption of the active run through OpenCode's
interrupt endpoint and clears queued prompts for the session on success. The run moves to
`Aborted` only after the backend confirms or state reconciliation proves it stopped. Pending
streaming drafts are stopped when cancellation succeeds and again on terminal finalization.
Native draft Stop uses the same interruption and draft-suppression semantics with a per-run
one-interrupt claim, no immediate Telegram reply, and a static outbox notice on interrupt failure
(§5.5 step 5).

### 5.7 Restart, sleep, and reconciliation

- On startup the daemon reconciles active runs and open confirmations with the OpenCode API before
  serving new work. The event stream is not assumed to replay missed events: `/api/event` is
  volatile, and the experimental log does not replay under default `opencode serve`
  (`events.persist=false`), verified in the
  [Phase 0.2 spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md). Reconciliation uses read
  endpoints (active sessions, messages, pending permissions/forms); open confirmations are
  reconciled on every connect/reconnect and restart as described in §5.10.
- Foreground `opencode serve` does **not** auto-resume runs after a crash (`SIGKILL` was verified);
  sessions can be left with a partial assistant message and an empty inbox. GhostLink must report
  the interrupted state and never auto-replay the prompt. Auto-resume under `--service` mode was not
  live-verified.
- A prompt whose delivery status is uncertain (for example, the daemon died while dispatching) is
  **not** sent again automatically. The bot asks the user whether to retry.
- Messages older than `timeouts.stale_message_secs` (based on Telegram `message.date`) are not
  executed silently after wake-up; the full message is shown and the user must choose Send anyway
  or Discard through a durable one-time TTL `stale_message` action (§5.9).
- The last successful Telegram polling contact is persisted as `runtime_state.last_poll_at`
  (Unix seconds). Every successful `getUpdates` response (including an empty/long-poll timeout)
  records contact; failed polls never update it. If the gap is strictly greater than 24 hours
  (86,400 s), the bot enqueues one deduplicated durable outbox notice per allowlisted private chat
  reporting that Telegram may have dropped older updates and then records the new contact; first
  start and gaps <=24 hours report nothing. See §5.9.
- On startup the outbox worker recovers `sending` rows left by an interrupted process to
  `pending` due immediately; pending rows remain due at their scheduled time. Outbox entries retry
  with bounded backoff and respect normalized Telegram `retry_after` on HTTP 429.
- `runtime_state.clean_shutdown` (`0` running/unclean, `1` clean stop) and `last_started_at`
  (Unix ms) track daemon lifecycle. A successful start after a previous `0` enqueues one
  deduplicated content-free outbox notice per allowlisted private chat; first start and clean
  restart stay silent (§5.11). While active runs exist, a best-effort `systemd-inhibit` sleep lock
  is held and released when idle or shutting down; SIGTERM/SIGINT performs a graceful shutdown and
  marks the clean state.

### 5.8 Durable Telegram outbox (Phase 4.2)

1. **What is outboxed.** Plain replies/notices (4096-character chunks) and final agent answers
   (Markdown→Telegram HTML chunks with plain fallbacks, or `ghostlink-response.md` above 12,000
   UTF-16 units) are persisted in the SQLite `outbox` table and delivered by one background worker
   started with the daemon. The worker wakes on enqueue notifications and the next due time, never
   holds the store mutex across a network await, and claims at most one `sending` row.
2. **What stays direct.** Interactive/security-critical UI remains synchronous direct Telegram
   calls with no automatic retry: busy Queue/Interrupt keyboards, permission and form
   documents/buttons, form field keyboards, `editMessageReplyMarkup` cleanup, and ephemeral
   `answerCallbackQuery` / `sendMessageDraft`. Action-bearing UI and approval decisions are never
   outboxed or retried, so a Telegram outage cannot duplicate a decision; informational failure
   notices after a fail-closed deny may enter the outbox. Callback query answers and drafts are
   never written to SQLite.
3. **Schema and ordering.** Schema v7 adds `outbox` (`id`, `chat_id`, `kind` =
   `text`/`html`/`document`, `payload` BLOB, `fallback_payload` BLOB, `parse_mode`, `filename`,
   `caption`, `purpose` = `notification`/`final_answer`/`run_notice`, `run_id`, unique
   `dedupe_key`, `status` = `pending`/`sending`/`done`/`failed`/`superseded`, `attempts`,
   `next_attempt_at`, timestamps in Unix milliseconds, `sent_message_id`, static `last_error_kind`).
   Claiming is strict global FIFO by ascending `id`: later items never overtake an earlier pending
   or retrying item. One slow or rate-limited item therefore delays later items (documented
   head-of-line trade-off for the single-owner personal bot); document fallback chunks are newly
   inserted rows at rejection time. Multi-chat ordering and deterministic retry timing are covered
   by loopback store/worker tests.
4. **Retry and fallback policy.** The Telegram client keeps single-attempt calls and parses
   `parameters.retry_after` only for HTTP 429/error_code 429, accepting positive JSON integers and
   clamping them to 86,400 seconds; missing, malformed, zero, negative, fractional, or non-integer
   values become `None` so the worker falls back to exponential backoff. For HTTP 429 the worker
   schedules `attempt_time + retry_after` seconds and never retries earlier. Transport drops,
   timeouts, and 5xx API errors use bounded exponential backoff with jitter: base 1 second, cap 5
   minutes, jitter in `[base/2, base]`; retries continue across multi-minute/10-minute outages.
   HTML 400 parse/entity/tag rejections convert the current row and subsequent pending HTML chunks
   of that final answer to plain text immediately (no infinite HTML loop). A permanently rejected
   final-answer document (for example 400/413) is atomically superseded by chunked HTML/plain
   fallback rows; transient document failures retry first. Other non-retryable 4xx responses mark
   the row `failed`; a final answer marks the run `Failed` and enqueues a terminal notice, while a
   standalone notification is logged with static error metadata only. Prompts/OpenCode actions are
   never auto-retried.
5. **Run and queue semantics.** Final-answer rows use deterministic dedupe keys
   `final:<run_id>:document` or `final:<run_id>:chunk:<index>` and `purpose=final_answer`.
   Reconciliation skips active runs that already have pending/sending final-answer rows, so it
   neither queries/re-sends prompts nor creates duplicate answer rows; if final-answer rows are
   already terminal after a crash before run finalization, reconciliation finalizes the run from
   the outbox state. `Done` is set only when all final-answer rows are `done`/`superseded` with no
   failures; queued next prompts start only after terminal delivery/cleanup. A permanent final
   delivery failure marks the run `Failed` and enqueues a deduplicated run notice; the next queued
   prompt starts after that run notice reaches a terminal state. A crash after delivery but before
   transitioning the run is recovered by reconciliation; a crash between run transition/cleanup
   and starting the next queued prompt remains a narrow recovery gap (no automatic prompt replay).
6. **Privacy and scrubbing.** Outbox payloads, fallbacks, captions, and filenames exist at rest
   only while a row is `pending`/`sending`; `done`, `failed`, and `superseded` transitions clear
   them in SQLite and the connection enables `PRAGMA secure_delete=ON` to overwrite freed cells.
   Minimal metadata (IDs, kind, purpose, attempts, timestamps, `sent_message_id`, static error
   marker, dedupe key) is retained for idempotency/diagnostics. `Debug` for outbox rows/inputs
   redacts payload, fallback, filename, and caption. Logs carry IDs, kinds, statuses, attempts,
   numeric API codes, and static error kinds only—never message/document content, token values, or
   Telegram error descriptions. Ambiguous `sendMessage` timeouts or crashes after Telegram accepts
   a send but before the local `done` update may duplicate an informational message on retry; this
   is allowed and documented, while actions/approvals are never outboxed.

### 5.9 Recovery part 1: stale updates and offline gaps (Phase 4.3a)

1. **Stale detection.** For every admitted message update, the dialogue compares
   `message.date` with the current clock and `timeouts.stale_message_secs`: a message is stale
   only when `now - message_date > stale_message_secs` (strictly; messages exactly at the threshold
   and future timestamps due to clock skew are fresh). The check runs before command parsing,
   form-answer routing, busy-session handling, or any OpenCode call, so stale commands and plain
   text never execute silently.
2. **Confirmation prompt.** A stale message with text creates a durable
   `pending_actions` row of kind `stale_message` with a random 32-hex key, original message text
   stored locally in `prompt_text`, no session binding, `from_id`/`chat_id` binding, and TTL
   `timeouts.confirmation_ttl_secs`. The HTML confirmation shows what will be sent (the full
   original message, HTML-escaped) with two buttons `sa:<key>` (**Send anyway**) and `sd:<key>`
   (**Discard**), both within Telegram's 64-byte callback-data limit. Messages whose escaped HTML
   exceeds 3500 UTF-16 units are first sent as a plain `stale-message-<short>.txt` document and the
   short button message follows only after the document upload succeeds. Both interactive sends
   are direct (never outboxed/retried); document upload failure shows no buttons, creates no
   pending action, and posts a fail-closed notice via the outbox; keyboard send failure consumes
   the action and posts a fail-closed notice. The inbox row is marked `dispatching` before
   handling and `done` after the fail-closed confirmation path, so the offset advances and the
   message is never redelivered or executed automatically. Stale messages without usable text get
   the static `Only text prompts are supported.` reply and no action.
3. **Callbacks.** `sa:`/`sd:` pass normal callback ingress admission (allowlist, private chat,
   strict `sa|sd:<16-32 lowercase hex>` parser) and then the atomic
   `take_pending_action_for_kind("stale_message")` guard bound to `from.id`/chat and TTL
   (`expires_at > now`). Wrong user, wrong chat, group, malformed, wrong-prefix, expired,
   double-clicked, or replayed callbacks answer `This action is no longer available.` and never
   execute or mutate the backend. Confirm removes the keyboard best-effort with
   `editMessageReplyMarkup`, answers the callback, and dispatches the stored original text once
   through the normal fresh-update path: commands go through the same strict parser and handlers;
   plain text follows current prompt/busy/queue/free-text form-answer logic. The stale message is
   never routed into a form or busy UI before confirmation. Discard consumes the action, removes
   the keyboard, answers briefly, and makes no prompt/session/backend change. Prompt/OpenCode
   failures after confirmation keep existing no-automatic-retry semantics; the action is consumed
   before dispatch so a crash in that narrow window cannot duplicate execution. A stale action
   created but not delivered (crash before keyboard send) expires naturally; keys are never
   logged or exposed in `Debug`.
4. **Expiry, restart, and reconcile.** Expired stale actions are rejected lazily by the atomic take
   (`Expired`, without consuming or executing) and are never taken as valid. Pending actions
   persist in SQLite across restarts, so an unexpired confirmation remains usable after restart.
   Reconciliation lists unconsumed stale actions, claims those with `expires_at <= now` atomically,
   removes their keyboards best-effort, and enqueues one expired notice; unexpired actions are left
   untouched and confirmable. There is no background expiry timer for stale confirmations; stale
   keyboards remain until clicked or reconciled.
5. **Offline gap reporting.** The poller stores `last_poll_at` (Unix seconds) in
   `runtime_state` after every successful `getUpdates` call, before dispatching the batch. If a
   previous value exists and the new contact time is strictly more than 86,400 seconds later,
   the poller enqueues (via the durable outbox, never a direct send) one
   `Offline gap` notice for each configured allowlisted numeric user ID treated as a positive
   private chat ID, using a per-incident dedupe key `offline-gap:<previous_poll_at>:<chat_id>`.
   It then advances `last_poll_at` to the max of the previous and current values. First start
   (no stored value), gaps <=24 hours, and future/skewed timestamps report nothing and never
   regress `last_poll_at`. Failed `getUpdates` calls leave `last_poll_at` unchanged and never
   report; the notice is therefore delivered on the first successful poll after startup/reconnect.
   Deduplication plus the runtime marker makes repeated polls/restarts silent once an incident is
   handled and still suppresses duplicates if a crash happened after enqueueing the notice but
   before updating `last_poll_at`. Stale messages that still arrive after a gap are confirmed via
   §5.9 steps 1–4. The notice states only that the bot was offline for more than 24 hours and that
   Telegram may have dropped updates (no exact count, message content, or IDs).
6. Open-confirmation reconciliation is detailed in §5.10; stale-message actions are independent
   of OpenCode pending permissions/forms and remain confirmable or expiring on their own schedule.

### 5.10 Recovery part 2: open-confirmation reconciliation (Phase 4.3.1)

1. **Relevant sessions and reads.** `Dialogue::reconcile` runs on daemon startup and every SSE
   (re)connect. Before local confirmation expiry/resume it collects a deterministic, deduplicated
   set of sessions from active runs in `runs`, unconsumed local permission actions in
   `pending_actions`, and active forms in `pending_forms`. Invalid session IDs are skipped with a
   static warning; the set is capped at 64 sessions per pass. For each valid session the daemon
   performs one single-attempt read of `GET /api/session/{id}/permission` and one of
   `GET /api/session/{id}/form` through the Basic-auth, loopback-only OpenCode client; no
   automatic retries occur and the store mutex is never held across the awaits. Both client
   methods validate the safe session ID before building the path, parse `{data:[...]}` tolerantly,
   reject blank/mismatched items, validate safe form IDs, and return sanitized errors.
2. **Fail-safe reads.** A session is reconciled only when both reads succeed and parse
   validly. If either read fails for transport, API, malformed shape/IDs, or invalid response,
   existing local permission actions and forms/UI for that session are left untouched: nothing is
   invalidated, recreated, approved, rejected, answered, or cancelled from missing data. The
   daemon logs only the session ID, static error kind, and HTTP status (no content, keys, or
   tokens) and continues with other sessions. Existing local expiry/resume reconciliation still
   runs for the failed session.
3. **Stale local confirmations.** When server reads succeed, locally unconsumed permission
   actions whose request ID is not in the server pending list are atomically consumed per
   key/session/kind (each consumed row's expiry task is aborted and its stale keyboard removed
   best-effort; no `reply_permission` call is made). Local active forms absent from the server
   pending set (or reporting a non-`pending` state) are atomically invalidated to `cancelled`,
   their form actions consumed, expiry tasks aborted, and keyboards removed best-effort without
   any `cancel_form` call. Busy-choice, stale-message, form, permission, and other-session rows
   are isolated by the targeted store updates; later callbacks for invalidated actions answer
   unavailable.
4. **Missed server confirmations.** Server-pending permissions/forms unknown locally are passed
   through the same handlers as `permission.asked` / `form.created`: only sessions with an active
   run and a positive private owner chat are eligible; the full escaped HTML UI is rendered or
   sent as a document before buttons/controls when long; one-time TTL actions and expiry tasks
   are persisted; permission delivery failure denies fail-closed once with a notice, and form
   delivery failure cancels fail-safe once with a notice. No permission or form decision is ever
   sent automatically just because the server reports it pending. Duplicate cleanup is enforced
   by store uniqueness, `permission_request_seen`, and `get_pending_form`: a server-pending
   permission whose request ID was already seen locally (including a consumed action whose
   reply failed) is not re-shown or resubmitted, and a form already known locally (active,
   submitting, or terminal) is never recreated or reset. Server list entries with a present
   non-`pending` form state are ignored for creation and treated as not pending.
5. **Preserve local progress.** Locally active permission actions whose request IDs are present
   on the server keep their existing key, buttons, Always-confirm preview, siblings, and expiry;
   locally active forms present on the server keep their `current_field`, accumulated answers,
   action key, and keyboard (existing reconciliation still resumes an undelivered prompt or
   schedules expiry). Repeated reconcile passes send no duplicate UI or actions; locally
   `submitting` forms keep their existing cleanup-without-resubmission behavior, and terminal
   local forms are not recreated when the server still lists the same ID.
6. **Ordering and finalization.** Reconciliation order is: stale-message expiry cleanup →
   server-confirmation reconciliation → local form reconcile (resume/expire/submitting cleanup) →
   local permission reconcile (schedule/expire) → outbox/run reconciliation and finalization.
   Server-absent confirmations are therefore cleared before a local expiry could send a backend
   decision, while expired local confirmations still present on the server (or when the server
   read fails) expire normally. If a run later finalizes after the server confirmed no pending
   confirmations, session UI cleanup runs on already-cleared state and only the normal single
   terminal answer/notice is sent. A narrow crash window remains between a successful server read
   and local action/keyboard persistence exactly as for live events.

### 5.11 Laptop operations: systemd notify, watchdog, sleep inhibition, shutdown, and crash notices (Phase 4.4)

1. **Minimal `sd_notify` protocol.** `ghost-linkd` sends Unix datagrams directly to
   `NOTIFY_SOCKET` (filesystem path or Linux abstract `@name`) without new crates or unsafe code.
   Missing or empty env is a no-op for local development/tests; invalid values, creation failures,
   and send failures are logged at most once with static error kinds only (never the raw socket
   value or notification payload) and never fail the daemon or a run. Messages are capped at 4 KiB.
   After credentials, Telegram webhook/command setup, lifecycle markers, the outbox worker, the
   sleep-inhibitor monitor, watchdog, and loop tasks are ready, the daemon sends `READY=1` right
   before waiting for termination. `STOPPING=1` is sent when SIGTERM/SIGINT initiates shutdown.
   `deploy/systemd/ghost-linkd.service` uses `Type=notify`, `NotifyAccess=main`, `WatchdogSec=60`,
   `TimeoutStartSec=30`, and `TimeoutStopSec=20`; existing `Restart=on-failure`, `RestartSec=5`,
   and all other hardening lines remain intact. It uses `ProtectHome=read-only` (not `true`) so
   trusted project paths under `/home` can be traversed read-only for startup config validation;
   `/home` remains non-writable and OS permissions/ACLs still protect the owner home, SSH files,
   and non-trusted files. `opencode.service` stays `Type=simple` with `Restart=on-failure` because
   OpenCode 2.7.0 does not emit READY/WATCHDOG notifications.
2. **Watchdog.** `WATCHDOG_USEC` is parsed strictly as a positive decimal integer of microseconds
   (zero/invalid disables); `WATCHDOG_PID`, when present, must parse and equal the daemon PID or
   the watchdog is disabled. The ping interval is `WATCHDOG_USEC/3`, clamped to at least 1 second
   and at most 1 hour (20 s for the production `WatchdogSec=60`). A background task sends
   `WATCHDOG=1` on that interval until shutdown; when the env is absent no pings are sent. A
   watchdog timeout or failure causes systemd to restart the unit through `Restart=on-failure`;
   notifications never bypass allowlist/confirmation/permission checks or the unit sandbox.
3. **Graceful shutdown.** SIGTERM and SIGINT (Ctrl-C) trigger cooperative shutdown: poll and event
   loops and their retry backoffs observe a `tokio::sync::watch` cancellation signal (also
   cancelling pending HTTP/SSE waits), `STOPPING=1` is sent, tasks are awaited with bounded
   timeouts and aborted if stuck, streaming draft workers and expiry tasks are aborted, the sleep
   inhibitor releases/reaps its child, the outbox worker is stopped without discarding persisted
   `pending`/`sending` rows (recovered on next start), and the clean-shutdown marker
   (`clean_shutdown=1`) is persisted before the daemon returns success
   (`ExitCode::SUCCESS`). `Restart=on-failure` therefore does not restart a clean stop. SIGKILL or
   a crash cannot set the marker, leaving the previous `clean_shutdown=0` value. `--check-config`
   and startup failure behavior are unchanged; marker updates happen only after fallible startup
   steps succeed.
4. **Sleep inhibition during active runs.** A background monitor polls `store.active_runs()` every
   second while cancellable on shutdown. While at least one run is active it starts one
   `systemd-inhibit --what=sleep --who=GhostLink --why=Active OpenCode run --mode=block cat` child
   with piped stdin and `/dev/null` stdout/stderr; the open stdin pipe keeps `cat` and the logind
   inhibitor alive. The child gets a cleared environment containing only a minimal `PATH`, so
   daemon credentials/environment never reach it. When active runs become empty or shutdown is
   requested, stdin is closed so `systemd-inhibit` releases the lock and exits, with a bounded
   grace period, kill fallback, and reaping to avoid zombies/leaks. Spawn failure or early child
   exit is non-fatal, logged once with static error kind/exit status, and is not retried until the
   next idle→active transition. Sleep inhibition is best-effort: polkit may deny it under the
   hardened service identity, and runs/final delivery never depend on it.
5. **Crash marker and restart notice.** `runtime_state` (schema v8) also stores `clean_shutdown`
   (`0` running/unclean, `1` clean stop) and `last_started_at` (Unix ms). Startup reads the previous
   marker: missing (first start) and `1` (clean stop) never notify; `0` (unclean previous exit)
   enqueues one static content-free notice (`GhostLink restarted after an unexpected shutdown.
   Active runs and pending confirmations will be reconciled.`) per allowlisted numeric user ID as
   a positive private chat and wakes the outbox worker. Each row uses a dedupe key derived from the
   previous start timestamp and chat (`crash-restart:<previous_start>:<chat_id>`), so repeated
   restarts or a crash after enqueue but before marker update cannot duplicate the same incident's
   notice. After enqueueing, startup persists a strictly newer `last_started_at` and the running
   marker `0` (in that order, so an early crash never turns a clean/absent marker into a false
   notice). Logs carry only recipient/insertion counts and static status, never chat IDs or notice
   text. Long-task completion needs no extra notification path: final answers and terminal run
   notices already go through the durable outbox with retries.

### 5.12 Incoming image attachments and albums (Issues #33, #93)

1. **Transport parsing and admission.** `ghost-link-tg` parses `message.photo` (array of
   `PhotoSize`; largest selected deterministically by area, then optional `file_size`, then
   dimensions) and `message.document` with MIME allowlist `image/jpeg`, `image/png`, `image/webp`
   into bounded `ghost-link-core` metadata. It also safely parses optional positive `message_id`
   and bounded `media_group_id` (1–128 ASCII alphanumeric, `_`, or `-`). `message.caption` becomes
   the existing `MessageUpdate.text`; absent or empty captions are handled gracefully. Non-image/
   non-PDF documents, stickers, video, `audio` music files, animations, other media, combined media
   keys, malformed group ids, and missing/invalid item metadata (empty/overlong/invalid `file_id`,
   non-positive or absurd size, invalid MIME) become the typed `MessageAttachment::Unsupported`
   marker. Album-capable core model types are `ImageAttachment` (safe item metadata),
   `MediaAttachment`/`Attachment` (extensible stored item kind with image, PDF, and voice
   metadata), and `MessageAttachment::{Image, Pdf, Voice, Album, Unsupported}` with
   `MAX_ALBUM_IMAGES = 10` and `MAX_ALBUM_BYTES = 30 MiB` decoded total; PDF documents are
   single non-album messages (§5.13), voice messages are single non-album messages (§5.14), and
   any PDF or voice item in a media group is refused atomically as unsupported. Normal allowlist by
   numeric `from.id` and private-chat admission still runs before any parsing/action/grouping in
   dialogue/poller and before any download; strangers and groups remain silent with no Telegram
   reply, inbox row, collection state, or backend call. Core types contain no raw bytes and redact
   `file_id`, filenames, and caption in `Debug`; `command_parse` returns `PlainText` for every
   message carrying an attachment so image and album captions never execute slash commands.
2. **Album collection, ordering, and inbox safety.** In-memory poller collection groups admitted
   album items by `(chat_id, media_group_id)` across adjacent polls with a **750 ms idle debounce**
   measured from the latest item and a **3 s absolute maximum** from the first item. A group
   flushes immediately when it reaches 10 items, and pending groups for a chat flush
   deterministically before a non-album message from the same chat is dispatched. Items are
   ordered by Telegram `message_id` ascending (fallback `update_id` when `message_id` is absent or
   invalid). While albums are pending, `getUpdates` uses a shortened 1 s timeout so debounce/max
   waits flush promptly. Every rate-limit-admitted item is inserted into `inbox` before its Telegram
   offset is acknowledged (I9/I15); duplicate `update_id` values are ignored without consuming
   rate-limit tokens and never re-added to a collection, while items dropped by I15 rate limiting
   are acknowledged without inbox rows.
   Collection state is memory-only: after a crash/restart, uncertain `received` album rows are
   never auto-dispatched or replayed (existing I6 no-replay behavior), and no OpenCode prompt is
   sent automatically. At flush all rows of the group are atomically marked `dispatching`, one
   merged admitted update is dispatched through the normal fresh/stale path, and all rows are
   atomically marked `done` on success; a direct Telegram send error leaves all rows `dispatching`
   with no partial prompt. An album with any unsupported/non-image/malformed item or more than 10
   items is refused atomically as one static notice with no OpenCode call/run/retry.
3. **Download, limits, and validation.** Metadata-only paths never download; downloads run only at
   dispatch (fresh, confirmed stale, or queued). Declared metadata checks reject unsupported items,
   over 10 items, oversized per-item reports, and an oversized reported album total before calling
   `getFile`. At dispatch the daemon resolves all `getFile` results, validates every returned
   relative `file_path` (bounded, no leading slash, `..`, control/whitespace, backslash, or unusual
   bytes; segments are URL-encoded when building `<api_base>/file/bot<token>/<path>`), checks
   per-item (10 MiB) and cumulative album (30 MiB) reported sizes, then downloads chunks with a
   30 s timeout, disabled redirects, zero-byte rejection, and a hard streaming cap for each
   remaining budget. Error messages and `Debug` never include the bot token or request URL; API
   error descriptions are scrubbed of token and `file_id`. Downloaded bytes are validated by magic
   (`FF D8 FF` JPEG, PNG signature, `RIFF....WEBP`) and must match the declared MIME; unknown or
   mismatched magic, empty/oversized bodies, and download failures refuse the entire album
   atomically with a static polite refusal, no OpenCode call/run, and no automatic retry. No
   temporary files are created; bytes stay in memory only.
4. **Prompt dispatch and lifecycle paths.** Fresh idle media prompts validate/prepare all items
   before creating a session/run or calling OpenCode, check any existing session's active run for
   the busy path first, then build one no-retry `POST /api/session/{id}/prompt` with the same
   idempotency `id`, `delivery: queue`, and `resume: true`. Single images keep the existing prompt
   text fallback `Please analyze the attached image.` and `name: image.<ext>`. Albums combine
   non-empty item captions in deterministic item order separated by a blank line, or use the
   static fallback `Please analyze the attached images.`; `files` is one ordered array of
   `PromptInputFile` entries named `image-1.<ext>`, `image-2.<ext>`, ... with
   `data:<canonical-mime>;base64,<payload>` URIs. `MAX_PROMPT_FILES` is 10; the adapter revalidates
   count, data URL MIME/base64/magic/per-file size/safe names before the HTTP call, omits `files`
   when empty (preserving text-only JSON), and redacts prompt text and all files in `Debug`/errors.
   One OpenCode prompt call is made per album; failure marks the single run `Failed`, clears the
   in-flight marker, replies honestly, and never replays automatically. Media messages bypass
   free-text form routing and are treated as media prompts (busy path while a run/form is active).
5. **Stale, busy, restart, and persistence.** Stale media apply before parsing/routing and require
   the one-time TTL `stale_message` confirmation: single-image HTML shows the full escaped caption
   (or `(image attachment)`) plus MIME/size metadata; album HTML shows the full combined caption
   (or `(image album, N images)`) plus per-item metadata summaries without `file_id`/filename. Long
   content is sent as the full stale document (caption plus metadata) before buttons, and the
   pending action stores caption text plus the safe attachment metadata list. Album metadata is
   validated before building a confirmation: oversized per-item/total or invalid/metadata-limit
   albums are refused statically with no pending action, keyboard, or download (and no internal
   store error). `Send anyway` re-downloads/validates all items once at dispatch; failures after
   confirmation report a static safe refusal without replay/retry; Discard and expiry never
   download. Busy Queue / Interrupt
   pending actions and `queued_prompts` preserve caption text and the metadata list without
   downloading; Queue/Interrupt/queued dispatch prepares all images once and calls OpenCode once,
   with failed preparation marking the run failed, clearing in-flight, and sending a safe notice
   without requeueing or retrying. SQLite schema remains **v9** with no SQL migration: Issue #33
   added nullable `attachment_json` TEXT columns to `inbox`, `pending_actions`, and
   `queued_prompts` via stepwise v8→v9 migration preserving rows. Issue #93 writes a
   backward-compatible **v2 JSON list** `{"version":2,"attachments":[...]}` of safe per-item
   metadata (`kind`, `file_id`, MIME, optional bounded `file_size`, sanitized `file_name`) and
   decodes the legacy v9 single-image object as a one-item list; §5.13 adds kind `pdf` and §5.14
   adds kind `voice` (`duration_secs` required only for voice, no filename/transcript). Readers
   reject corrupt/unknown, base64/data-URL, overlong, over-count, kind/MIME, duration, and
   out-of-bounds size metadata without echoing content. Bytes, base64, transcripts, and captions
   beyond existing `message_text`/`prompt_text` are never stored; `Debug` redacts all identifiers/filenames/captions. `update_id` duplicate
   suppression and pending/queue round-trips continue to work with metadata lists, and logs contain
   only chat/run/session IDs, static error kinds/statuses, MIME types, counts, and byte counts
   (never `file_id`, filename, caption, base64, token, or error descriptions).

Deployment and live verification (2026-12-31, Issue #33): release `ghost-linkd` built from main
`4b5f4a1` (SHA256
`32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) was installed on the
target host and SQLite migrated from schema v8 to v9 preserving rows (pre counts: inbox 62,
chat_state 1, runs 22, pending_actions 10, pending_forms 3, queued_prompts 0, outbox 50,
runtime_state 3; active runs 0; `quick_check` ok before/after). The owner's local TUI bridge
(outside this repository) was updated and live-verified for Telegram→TUI photos/image documents
up to 10 MiB and TUI→Telegram `sendPhoto` up to 4 images per message (no echo; 31 loopback bridge
tests), and the GhostLink bot passed a real OpenCode Go photo prompt delivered through the
durable outbox plus a real `shell` permission Once flow. SQLite stores metadata only (inbox
metadata rows 1, pending/queued metadata 0) and journal scans found 0 base64/data URLs. At that
step the bot supported one image per message up to 10 MiB (JPEG/PNG/WebP). Later P0.1
(2027-01-02) deployed release `ghost-linkd` built from main `f5d64a4`/schema v9 (no migration)
and live-verified synthetic multi-image albums (§5.12) and single PDF documents (§5.13;
`pdftotext` 26.12.0 verified as `ghostlink` under service hardening) through the durable outbox;
opt-in voice transcription (§5.14) is deployed but remains disabled by default/not live-verified
(owner postponed voice; config reverted to pre-media without `[voice]`). See the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md) and the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md). Later on
2027-01-02 P1.7 deployed release `d1f1e43`/schema v10, completed the P1.5/P1.6 manual smoke,
cut over to sole `ghost-linkd` with owner bridge inactive+disabled and legacy port `49374`
retired, routed the owner TUI to `4096`, and passed fallback/reboot checks; see the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md). P1.8 security gate
and P2.1–P2.3 remain pending.

Read-only operational tooling (2026-12-31, Issue #87; cutover mode added 2027-01-02, Issue #128):
`scripts/health-check.py` is a stdlib-only read-only helper that verifies systemd states,
single-poller rules for either `--mode hybrid` (pre-cutover/rollback) or `--mode cutover`
(post-cutover current host), unauthenticated loopback `/api/info` (HTTP 401 JSON object), and
optional `mode=ro` SQLite checks (schema, `quick_check`, `clean_shutdown` consistency, aggregate
counts, and metadata base64/data URL pattern scan). It emits static/aggregate human or JSON output
without secrets, IDs, paths, or host mutation; on 2027-01-02 both cutover-mode checks passed on the
target host after reboot. See the [operator runbook](runbook.md#read-only-hybrid-health-check),
the [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md), and the
[health check report](isolation/2026-12-31-hybrid-health-check.md).

### 5.13 Single PDF documents with bounded local extraction (Issue #94)

1. **Transport parsing and admission.** Allowlisted private-chat `message.document` updates with
   exact trimmed/case-normalized MIME `application/pdf` (parameters/other MIME/octet-stream/
   non-PDF documents rejected as `MessageAttachment::Unsupported`) become bounded
   `PdfAttachment` metadata (`file_id`, optional positive `file_size` up to 1 GiB metadata, optional
   sanitized `file_name`; MIME fixed `application/pdf`). `file_size` above
   `MAX_PDF_ATTACHMENT_BYTES = 10 MiB` is retained only so dispatch can refuse before download;
   larger than 1 GiB, invalid `file_id`, inline payload markers, and malformed fields become
   `Unsupported`. A valid `media_group_id` with a PDF document is left `Unsupported` (and the
   poller album builder also refuses any non-image item) so the entire album is refused atomically
   with no download; albums remain image-only. Combined photo/document or other media keys are
   `Unsupported`. Captions become existing `MessageUpdate.text`; any attachment forces
   `CommandParse::PlainText` and bypasses free-text form routing. Admission/allowlist checks run
   before parsing/download; strangers and groups stay silent.
2. **Download and magic validation.** Metadata-only paths never download. At fresh/confirmed
   stale/queued dispatch, `getFile` and the Bot API file endpoint are reused with validated relative
   `file_path`, disabled redirects, 30 s timeout, zero-byte rejection, hard 10 MiB streaming cap,
   and token/`file_id`/error scrubbing. A reported `file_size` or downloaded length over 10 MiB is
   refused as too large before extraction. The payload must be non-empty, at most 10 MiB, and
   start with the exact `%PDF-` magic prefix; mismatch/truncated/unknown/empty bodies receive a
   static invalid/download-failed refusal with no OpenCode call, session, or run.
3. **Bounded local `pdftotext` extraction.** Validated bytes are written to a unique
   service-private temporary file (mode `0600` under the environment temp directory) and processed
   with the fixed binary `pdftotext` and fixed argv
   `-q -enc UTF-8 -f 1 -l 101 <temp_path> -`, with no shell, cleared environment plus minimal
   `PATH=/usr/bin:/bin`, null stdin/stderr, and a 10 s timeout with kill+reap. The temporary file
   is removed by a guard on every success, error, timeout, or drop path. Stdout is read with a
   raw cap (`PDF_STDOUT_READ_CAP_BYTES = 1 MiB`; exceeding it terminates the child and marks
   truncation). The `-l 101` bound is a page probe over the first 100 pages plus one extra page;
   poppler emits one form-feed (`\x0c`) page separator per page including the last, so raw stdout
   is split on form feeds (dropping only the single trailing empty segment after the final
   separator, while counting an empty interior/101st page), used to detect more than 100 pages,
   and only the first `MAX_PDF_PAGES = 100` pages are joined and kept. Page text is joined with
   blank lines, decoded lossily, stripped of NUL/control characters except newline/tab, trimmed,
   and bounded to `MAX_PDF_TEXT_CHARS = 100_000` Unicode scalar values on a UTF-8 boundary; when
   a page/character/output cap is reached a fixed truncation marker is appended once. Empty/
   whitespace output, non-zero exit, timeout, encrypted/unreadable/corrupt input, I/O failure, and
   missing `pdftotext` produce a typed failure and static refusal (`Could not extract readable
   text from the PDF document. It was not sent to OpenCode.`) with no OpenCode call/run/retry.
   The extractor is injectable in dialogue tests so CI does not require `poppler-utils`;
   deployment must verify `pdftotext -v` under service hardening.
4. **Prompt text and raw pass-through policy.** Extracted text is transient only. The prompt text is
   the caption (or `Please analyze the attached PDF document.`) followed by a fixed delimiter
   section containing the bounded text:
   `----- BEGIN EXTRACTED PDF TEXT -----` / `----- END EXTRACTED PDF TEXT -----`. The single
   prompt request has no `files` entry (raw PDF is never sent to OpenCode); one no-retry prompt is
   made. Fresh idle PDFs prepare/download/extract before creating a session or run so failures
   leave no orphan session; existing busy sessions offer Queue/Interrupt first and store only
   metadata+caption. Prompt failures mark the run failed, clear in-flight state, send the existing
   static prompt-failure reply, and never retry.
5. **Stale, busy, queued, and persistence rules.** Stale PDF metadata is validated before
   confirmation: oversized/invalid metadata is refused statically with no pending action,
   keyboard, or download. Valid stale PDFs show the full escaped caption (or `(PDF document)`)
   plus `PDF: application/pdf (<size> bytes)`/`(size unknown)` without file_id/filename; long
   content is sent as a full document before buttons. Send anyway downloads/extracts once and
   sends one prompt; Discard and expiry never download; post-confirm failures are static and
   never retry. Busy Queue/Interrupt pending actions and queued prompts carry only safe metadata
   and caption; queued dispatch downloads/extracts once and fails the run with a static outbox
   notice without requeue/retry. SQLite schema remains **v9** with no migration: `attachment_json`
   v2 lists encode kind `pdf` (`kind`, `file_id`, `mime`, optional `file_size`, optional
   `file_name`) alongside images, while legacy v9 single-image objects and v2 image lists still
   decode; multiple PDFs/mixed PDF+image lists and corrupt/base64/data-URL/out-of-bounds metadata
   are rejected. Extracted text, PDF bytes/base64, captions beyond existing text columns, and
   `file_id`/filename/caption never appear in logs or `Debug`; logs carry only IDs, static kinds,
   statuses, MIME, byte counts, character counts, and truncation flags. `/Debug` redacts PDF
   `file_id`/filename/caption/extracted text.

### 5.14 Opt-in voice messages with bounded transcription (Issue #95)

1. **Transport parsing, admission, and metadata.** Only allowlisted private-chat Telegram
   `message.voice` messages are supported; `audio` music files, stickers, video, other media,
   combined media keys, voice in a `media_group_id` album, and malformed metadata become
   `MessageAttachment::Unsupported`. The voice object must have a valid bounded printable
   `file_id`, an integer `duration` in 1–300 s (`MAX_VOICE_DURATION_SECS`), optional `mime_type`
   absent or trimmed/case-insensitive `audio/ogg`, and optional positive `file_size` up to 1 GiB
   metadata (`MAX_VOICE_REPORTED_FILE_SIZE`); sizes over 10 MiB are retained only so dispatch can
   refuse before download. There is no filename. `VoiceAttachment` fixes MIME `audio/ogg`, stores
   `file_id`, `file_size`, and `duration_secs`, redacts `file_id` in `Debug`, and supports Ogg/Opus
   magic (`OggS` at byte 0 and complete `OpusHead` within the first 64 bytes). Captions become
   existing message text; attachments force `CommandParse::PlainText` and bypass free-text form
   routing. Strangers, groups, and channels are dropped silently before parsing/download.
2. **Explicit opt-in and model validation.** Transcription is disabled unless
   `[voice] transcription_model = "<provider>/<model>"` is configured in TOML. The value is
   validated at startup with the existing strict model syntax (plain `provider/model`, no variant,
   whitespace/control characters, backslashes, URL/query syntax, or `..`/`//` traversal); absent or
   empty means disabled, unknown fields fail fast, and configuration errors/log summaries never
   echo raw values (only `voice_enabled`). Without a configured model, fresh/stale/busy/queued voice
   messages receive the static refusal `Voice messages are not enabled.` with no `getFile`,
   download, catalog, transcription, prompt, run, or retry. When enabled, fresh idle (and confirmed
   stale/queued) dispatch queries the location-scoped catalog
   `GET /api/model?location[directory]=<trusted project>&types=chat` with the URL-encoded exact
   trusted project path and requires an exact enabled provider/model match whose `type` is `chat`
   or `transcription` and whose `capabilities.input` includes `audio`; missing, disabled,
   wrong-type, non-audio, malformed/HTTP-error, or wrong-project states receive the static refusal
   `Voice transcription is not available right now.` with no download/transcription/prompt/run or
   retry. `ModelInfo` parses `type` and `capabilities.input` tolerantly without affecting `/models`
   listing/sorting/display.
3. **Download, Ogg/Opus validation, and transcription.** Metadata-only fresh-busy/stale/queued
   paths never download; metadata is validated first and oversized/invalid metadata is refused
   before confirmation or download. At fresh, confirmed stale, or queued dispatch, `getFile` and
   the validated Bot API file endpoint are used with a validated relative path, disabled redirects,
   30 s timeout, zero-byte rejection, token/`file_id` scrubbing, and hard 10 MiB streaming cap
   (`MAX_VOICE_ATTACHMENT_BYTES`). Downloaded bytes must be non-empty, ≤10 MiB, and match Ogg/Opus
   magic; mismatches/truncated/delayed `OpusHead` (beyond first 64 bytes)/oversized/download
   failures receive static refusals with no transcription/prompt/run/retry. The adapter's single
   `transcribe_audio` attempt revalidates model ref (no variant), non-empty/≤10 MiB Ogg/Opus bytes,
   and sends `POST /api/experimental/generate/transcription` with JSON
   `{model:{providerID,id},audio:{data:<base64>,mime:"audio/ogg",name:"voice.ogg"}}` under a
   bounded 60 s timeout, with no retry. The response must be `{data:{text,...}}` (extra fields
   tolerated); text is trimmed and must be non-empty and at most 20,000 characters or the static
   refusal `Could not transcribe the voice message. It was not sent to OpenCode.` is sent. Base64
   and audio exist only transiently in memory and the loopback request; request/response `Debug` is
   redacted and API/transport errors scrub password/base URL, model/provider identifiers, base64,
   data URLs, `voice.ogg`, and URI tokens.
4. **Transient transcript and dispatch lifecycle.** A valid transcript becomes prompt text as-is
   (no delimiter/caption prefix and no `files` entry), is sent by one no-retry
   `POST /api/session/{id}/prompt` with existing `delivery: queue`/`resume: true` semantics, and is
   never written to SQLite (including `prompt_text`, `pending_actions`, `queued_prompts`), logs, or
   `Debug`. It is treated as plain prompt text even if it starts with `/` and never executes slash
   commands/forms. Fresh idle voice checks enabled config, metadata, and existing-session busy state
   in order; a busy session stores only `VoiceAttachment` metadata plus caption (or empty text) in
   the Queue / Interrupt pending action with no catalog/download/transcription until dispatch.
   Model validation, download/magic validation, and the single transcription happen before creating
   a session or run so failures leave no orphan session; the run is created only after a valid
   transcript, and prompt failure marks the run failed, clears in-flight state, replies with the
   existing static prompt-failure reply, and never retries. Queued dispatch performs the same
   validation/download/transcription once; preparation/transcription failure clears in-flight
   state, marks the run failed, sends a static refusal notice through the outbox, and never
   requeues/retries. Stale voice validates metadata before showing the one-time TTL Send
   anyway/Discard confirmation with the full escaped caption (or `(voice message)`) plus
   `Voice: audio/ogg, <duration>s (<size> bytes)`/`(size unknown)` metadata (no `file_id`/filename);
   long content is delivered as a full document before buttons, Discard/expiry never
   download/transcribe, Send anyway validates model/downloads/transcribes once, and post-confirm
   failures are static with no retry. Logs contain only chat/run/session IDs, static kinds/statuses,
   MIME, byte/duration/character counts, and error kinds — never transcript, caption, audio bytes,
   base64, `file_id`, filename, token, or raw errors. Schema remains **v9** with `attachment_json` v2
   lists `{"version":2,"attachments":[{"kind":"voice","file_id":...,"mime":"audio/ogg",
   "file_size":...,"duration_secs":...}]}` (voice is single-item only, no filename; duration on
   image/PDF or missing/invalid duration on voice is rejected; legacy v9 single-image decode
   unchanged). No local STT/Whisper dependency, no host/deploy/config change, and production
   remains disabled until the owner configures an audio-capable model and live-verifies synthetic
   audio.

### 5.15 Ingress rate limits (Issue #117)

ADR-0007 §5 / invariant I15 adds memory-only ingress rate limiting in `ghost-linkd` before inbox
insertion, parsing, backend calls, or actions, and strictly after allowlist/private admission
(and, for messages, after the duplicate `update_id` check so duplicates never consume tokens):

- Optional `[rate_limits]` TOML settings with `deny_unknown_fields` and fail-fast validation:
  `enabled = true`, `message_capacity = 20`, `message_refill_per_min = 30`,
  `callback_capacity = 12`, `callback_refill_per_min = 12`, `emergency_capacity = 5`,
  `emergency_refill_per_min = 5`; capacities must be in 1–1000 and refills in 1–10,000 per minute.
  Changes take effect only via config file plus service restart (no live reload); invalid/unknown
  values fail `--check-config`/startup without raw values in errors or logs. The loaded-config
  summary logs only the enabled flag and numeric limits, and `enabled = false` bypasses limits for
  rollback.
- Bounded in-memory token buckets keyed by `(from_id, chat_id)` for three independent streams:
  Message (text, media, non-emergency commands including `/mode` in both modes), Callback
  (callback queries), and Emergency (`/cancel` and `/stop`, including the optional valid `@bot`
  suffix and no extra arguments; matched before general command parsing). Rates are continuously
  refilled per second from per-minute rates (`tokens += elapsed_seconds * refill_per_min / 60`),
  capped at capacity.
- Album media-group items reserve one Message token per `(chat_id, media_group_id)` on the first
  item. Members covered by the active reservation are admitted without consuming additional tokens
  even if the bucket is empty. If the first item has no token, the group is marked denied for a
  15 s reservation TTL (longer than the 3 s album collection maximum) so all remaining items are
  dropped without consuming tokens or inserting partial inbox rows. Allowed album items still go
  through the normal inbox/collection path.
- Over-limit messages, album items, and callbacks advance the offset and are dropped with no inbox
  row, no command/form parsing, no backend call, no pending-action consumption, no queued-prompt
  change, and no Telegram action. At most one static content-free best-effort warning per chat per
  60 s window is sent directly via `sendMessage` for over-limit message/emergency drops (never for
  callbacks); warning send failures are logged statically and never fail the poll loop. Logs carry
  only static identifiers, counts, stream kind, warning flag, and error kind, never content,
  captions, command arguments, callback data, file IDs, or tokens.
- Bucket, album-reservation, and warning maps are bounded (512 entries each) with idle GC (10 min
  buckets, 15 s reservations, 60 s warnings) and oldest-entry eviction; a full warning map drops
  new warnings rather than exceeding the bound. State is memory-only and resets on daemon restart;
  SQLite schema is unchanged. The poller exposes injected config/clock builders for deterministic
  tests and reports a `rate_limited` count per poll batch.

### 5.16 Scoped command-menu lifecycle (Issue #119)

ADR-0007 §6 implements a scoped Telegram command menu so the allowlisted owner never sees
non-working command hints:

- `ghost-link-tg` adds `set_my_commands_for_chat(commands, chat_id)` and
  `delete_my_commands_for_chat(chat_id)`. The scoped setter sends `setMyCommands` with
  `{commands:[...], scope:{type:"chat", chat_id:<positive>}}`; the clearer sends
  `deleteMyCommands` with `{scope:{type:"chat", chat_id:<positive>}}`. Both validate positive
  `chat_id` before any network request, reuse the existing JSON transport/timeouts/token-scrubbed
  errors, and preserve the unscoped `set_my_commands` for compatibility (no daemon usage).
  `BotCommand` entries validate Telegram limits before the request (1–32 lowercase ASCII letters,
  digits, or underscores for the command name; 1–256 non-whitespace, non-control characters for
  the description; at most 100 commands; empty command arrays are serialized as `[]`).
- `BotCommand::default_commands()` contains only commands implemented by the unified daemon
  (`start`, `help`, `mode`, `projects`, `project`, `new`, `sessions`, `resume`, `alias`,
  `aliases`, `unalias`, `models`, `model`, `variant`, `status`, `cancel`; `/stop` remains an
  alias) and all entries pass validation. Issue #121 P1.4 added `/mode`; Issue #125/P1.6 added
  `/alias`, `/aliases`, and `/unalias`; both modes use the same command list because commands
  work in both modes.
- `ghost-linkd::menu` exposes `sync_command_menu(telegram, owner_chat_ids, commands, timeout)` and
  `clear_command_menu(telegram, owner_chat_ids, timeout)`. It converts `allowed_user_ids` through
  `allowed_private_chat_ids` (positive, sorted, deduplicated `i64` IDs) and ignores non-positive
  IDs inside the helper as well. Requests run sequentially under one bounded total timeout per
  operation (5 s in production), consuming the remaining budget for each chat; failures, `false`
  results, and timeouts are logged with static operation/error-kind/HTTP-status fields only and
  returned in a counts-only report. Logs never include chat IDs, command content/descriptions,
  tokens, or raw Telegram error descriptions.
- Startup calls `sync_command_menu` after `deleteWebhook` and before lifecycle markers/`READY=1`.
  Menu sync is best-effort: failures/timeouts never fail startup or prevent `READY=1`; the daemon
  logs `Telegram bot commands registered` with static target/registered/failed/timed-out/command
  counts and continues. The helper is the hook for future P1.4 mode/command-list resyncs.
- Graceful shutdown ordering: after SIGTERM/SIGINT triggers shutdown and `STOPPING=1`, poll/event
  loops, dialogue background tasks, inhibitor/watchdog, and the outbox worker stop as before;
  then `clear_command_menu` sends scoped `deleteMyCommands` for the same positive owner chats
  under a bounded total timeout (5 s, well under `TimeoutStopSec=20`), and then the daemon writes
  `clean_shutdown=1` and exits success. Clear failures/timeouts log static counts only and never
  fail shutdown or prevent the clean marker/exit 0; repeated clear is idempotent.
- Crash edge: SIGKILL, crash, or power loss can leave the scoped menu visible until the next
  daemon start (which resyncs it) or the guarded P1.7 emergency fallback script clears it. Normal
  startup and graceful-stop operation never advertises non-working commands. The fallback script
  clear was updated/smoked in P1.7 (`clean_shutdown=1`/menu cleared on graceful stop; fallback
  inactive path clears the menu). No config fields, SQLite schema changes, systemd unit changes,
  or model changes are part of this step.

### 5.17 Pult and bridge modes (Issue #121)

ADR-0007 §1–§2 / P1.4 implements per-chat modes and bridge inbound routing inside `ghost-linkd`
with the bounded full-session mirror in §5.18 and aliases/switch markers in §5.19, without cutover/
fallback (P1.7), schema changes, or model changes:

- **Mode state and `/mode`.** Every chat has `pult` (default for missing `chat_settings` rows and
  new chats) or `bridge`, read/written through existing store `get_mode`/`set_mode` APIs. Core
  command parsing accepts strict `/mode` (show current), `/mode pult`, and `/mode bridge`
  (exact lowercase, optional valid `@bot` suffix); invalid arguments, extra tokens, uppercase or
  malformed slash forms become static invalid/usage replies without echoing raw input. `/mode`
  is a normal Message-stream update in both modes (not Emergency). A successful set stores the
  mode and replies with a static confirmation such as `Mode: bridge.`; it does not auto-switch
  projects/sessions or replay history, is allowed during an active run, and emits a durable switch
  marker only when the explicit mode actually changes (§5.19); a same-mode `/mode pult|bridge`
  reply emits no marker while still performing the P1.5 mirror recheck.
- **Commands are unified in both modes.** All commands (`/start`, `/help`, `/mode`, `/projects`,
  `/project`, `/new`, `/sessions`, `/resume`, `/alias`, `/aliases`, `/unalias`, `/models`, `/model`,
  `/variant`, `/status`, `/cancel`/`/stop`) are parsed and handled by the daemon in both modes;
  unknown slash commands and malformed commands receive static replies and are never forwarded as
  prompts. Messages carrying attachments/captions still bypass slash-command and free-text-form
  parsing.
- **Pult mode** preserves existing behavior: ordinary text, media, PDF, and voice auto-create a
  session when none is bound. Every Telegram-originated prompt in both `pult` and `bridge` modes
  ends with the plain-text marker `└─ Отправлено из Telegram` appended transiently exactly once at
  request build/dispatch (ADR-0008).
- **Bridge mode without a bound session.** Ordinary non-command text/media receives the static
  instruction `No session is bound in bridge mode. Use /resume <alias|session-id> or /new to bind a
  session first.` before media metadata refusal, download/preparation, OpenCode calls, session
  creation, run creation, or queueing. Stale messages still require the normal Send anyway /
  Discard confirmation before dispatch; confirming with no bound session yields the same static
  instruction after the one-time action is consumed, with no prompt/run. `/new` and `/resume`
  explicitly bind a session; `/mode` does not auto-create one.
- **Bridge mode with a bound session.** Ordinary text and images/albums/PDF/voice use the existing
  daemon pipeline (allowlist/private admission, rate limits, inbox, stale confirmation,
  busy-session Queue/Interrupt, queued dispatch, one run per session, permissions/forms,
  media limits, and durable outbox) targeting the exact bound session; bridge never auto-creates
  a session. Prompt text gets the plain-text final line `└─ Отправлено из Telegram` appended
  transiently at request build/dispatch in both modes: text `text\nmarker`; image/album caption or
  fallback plus marker; PDF caption/fallback, fixed delimiters/extracted text, then marker; voice
  transcript plus marker. The marker is appended exactly once in both `pult` and `bridge` modes,
  is never persisted in SQLite inbox/`prompt_text`/pending/queued/outbox rows, never logged with
  content, and never executes commands or forms. Queued, busy-callback, and stale-confirmed
  prompts keep their original stored caption/text and append the marker unconditionally when
  dispatch actually builds the prompt request (switching modes before dispatch does not change
  the marker; no schema change is needed).
- **Outbox semantics.** Final answers, run notices, static replies, permissions, forms, busy UI,
  stale confirmation, and media flows behave identically in both modes; Telegram-originated runs
  deliver final answers/notices through the existing durable outbox with retries, 429 handling,
  FIFO/dedupe, and terminal payload scrubbing (an explicit improvement over the old local
  bridge's direct prompt/reply path).
- **`/status` and `/help`.** Both show `Mode: pult|bridge`, the current trusted project
  (`Project: <name>` or `none`), bound session (`Session: <alias> (<id>)` when a chat/project
  alias exists, else `Session: <id>` or `none`; §5.19), and a live mirror state line shared with
  the reverse-mirror worker (§5.18); never filesystem paths.
  `Mirror: disabled` appears only when no session is bound, `Mirror: active` for any bound
  session in either `pult` or `bridge` mode, and `Mirror: paused: session unavailable` after an
  unavailable bound session (ADR-0008). `/status` keeps
  backend, model, active-run, pending-confirmation, and pending-form lines unchanged otherwise;
  mode changes during an active run are reflected immediately while the run's final answer is
  unaffected. `/help` includes `/mode` usage, the pult/bridge binding difference, the
  unconditional Telegram-origin marker note, the durable outbox final-answer note, and the
  full-session user/assistant mirror signatures (ADR-0008).
- **Menu and scope.** `BotCommand::default_commands()` includes `/mode`
  (`mode` — "Show or switch pult or bridge mode"); the scoped menu helper and lifecycle are
  unchanged and both modes advertise the same working command list. P1.6 adds `/alias`,
  `/aliases`, and `/unalias` menu entries in §5.19 (Issue #125); cutover/fallback was executed in
  P1.7 on 2027-01-02 and the pilot smoke completed.
  No new tables/columns, no unit/host changes, and no model changes in this step.

### 5.18 Full-session TUI/GUI↔Telegram mirror (Issues #123/#136, ADR-0008)

ADR-0007 §3 / P1.5 plus ADR-0008 / Issue #136 implements the bounded full-session mirror inside
`ghost-linkd` as a shared runtime/control (`MirrorControl`) with a bounded poll worker
(`MirrorWorker`):

- **Targets and polling.** Allowlisted positive private chats with a bound safe session are
  polled in **both `pult` and `bridge` modes**; unbound chats never poll OpenCode for mirroring.
  Idle sessions continue mirroring (no active run required). The worker polls every
  `[bridge] mirror_poll_ms` (default 1000, valid 750–5000), enforces a global
  `max_concurrent_mirrors` cap (default 4, valid 1–32; bounded tasks/chats), and uses bounded
  deterministic error backoff `1, 2, 4, 8, 15` s capped at 15 s, reset on success. Shutdown
  cancels pending requests and joins bounded before menu clearing/clean shutdown marker.
- **Session-aware cursors.** Cursors live in `bridge_cursors` keyed by `(chat_id, session_id)`
  with metadata only (`last_message_id`, `last_created`, `updated_at`; schema v10 unchanged, no
  migration). On first bind with no usable cursor, the daemon bootstraps to the newest existing
  mirrorable `type=user` or `type=assistant` message ID or empty marker **without forwarding
  history**. Session changes reset/delete the old row and bootstrap the new session without
  replay; daemon restart with an existing cursor resumes safely. Existing P1.5/user-only cursors
  remain valid. Mirrorable messages are sorted oldest→newest; selection uses the stored message
  ID if present in the fetched window, otherwise the `created > last_created` fallback when
  available, with safe handling for missing timestamps. The cursor advances only after a message
  is delivered or permanently skipped; transient failures retain it and retry.
- **Message filtering.** Selection includes `type=user` and `type=assistant` messages.
  Idle/system/synthetic/shell/skill/compaction/switching messages are ignored. Echo suppression
  skips user messages with the `└─ Отправлено из Telegram` marker, legacy
  `Отправлено из Telegram:` prefix, legacy `msg_tg_<update_id>` IDs, daemon
  `msg_<32 lowercase hex>` prompt IDs, and own bot messages; skipped messages log static reasons
  and advance the cursor.
- **Assistant completion and signatures.** Assistant messages use
  `SessionMessage::assistant_text()` (text content parts only; reasoning/tool/non-text parts are
  ignored and assistant images are never mirrored). If `finish` is absent (streaming/partial),
  the daemon does **not** mirror the message and does **not** advance the cursor past it; it
  stops that polling cycle (`Ok`) and retries on the next poll so the finalized text is delivered
  once. If `finish` is present and text is empty/whitespace/tool-only, it is skipped with a static
  log reason and the cursor advances. Finalized non-empty assistant text is HTML-escaped/chunked
  ≤4000 UTF-16 code units with the distinct escaped italic signature
  `<i>└─ Ответ из <instance_label>.OpenCode.TUI</i>` appended only to the last chunk. TUI-origin
  tool-call assistant entries with a `finish` value and non-empty visible text mirror once;
  empty/tool-only steps are skipped/advanced.
- **Origin dedupe and bounded pagination.** Each assistant message's nearest preceding user
  message in the ordered session sequence determines origin: Telegram-originated user messages
  (`telegram_origin_skip_reason` above) cause the assistant and all subsequent assistant entries
  after that user prompt to be skipped with a static log reason and cursor advance until the next
  user prompt, so the durable outbox final answer is delivered once and never duplicated.
  TUI-originated user messages allow their finalized assistant text to mirror. OpenCode
  `GET /api/session/{id}/message` pagination (`limit` ≤200, first page `order=asc|desc`, optional
  `type=user|assistant`, opaque `cursor`) is bounded to at most **4 message pages** per cycle
  plus at most **4 older origin-lookup pages** (never unbounded). First pages send `order`;
  cursor pages omit `order` (OpenCode rejects cursor combined with order and infers order from
  the cursor) and pass the same optional `type` filter as the first page. Origin lookup follows
  the same unfiltered cursor chain as the first message page and retains only `type=user` nodes
  from older pages. If origin truly cannot be determined after the bound (or there is no
  preceding user), the assistant is fail-safe skipped with a static log reason and cursor
  advanced rather than risking a duplicate Telegram answer; transient lookup failures back off
  and retain the cursor.
- **User text and images.** User text is HTML-escaped and chunked to ≤4000 UTF-16 code units
  without splitting surrogates or HTML entities, with the italic signature
  `<i>└─ Отправлено с <instance_label>.OpenCode.TUI</i>` appended only to the last chunk.
  `[bridge] instance_label` defaults to `GhostLink` (1–32 safe ASCII `[A-Za-z0-9._-]`, validated
  fail-fast, never hostname-derived, HTML-escaped). Inline user files are validated fully before
  any send: JPEG/PNG/WebP declared MIME must parse `ImageMime` and match magic, base64 length is
  bounded before decode (≤10 MiB decoded), at most 4 valid images per message, non-inline/
  unsupported/malformed/oversize/mismatch attachments are skipped with static reasons while
  remaining text/images still mirror; if nothing supported remains the message is permanently
  skipped. Images send `sendPhoto` in order; the first carries escaped text + newline + signature
  when it fits the 1000 UTF-16 safe caption budget, otherwise a signature-only caption with text
  sent separately in chunks (signature on the last chunk); later images carry no caption.
- **Availability/pause.** Before syncing, `get_session` must succeed and return a matching
  `location.directory` exactly equal to the chat's trusted project path (no canonicalization);
  404/deleted, archived (`archived`/`time.archived` markers, otherwise unavailable/404), missing/
  mismatched location, or invalid session IDs pause that chat/session with status
  `Mirror: paused: session unavailable` and one static content-free notice per pause event
  (best-effort direct). No notice spam, no automatic switch. Transient 5xx/network errors back off
  without pausing. Mirroring resumes only after an explicit successful `/resume`, `/new`, or mode
  change (shared Dialogue control hook clears pause and wakes/rechecks; failed commands do not);
  switching between `pult` and `bridge` with a bound session keeps mirroring active.
- **Delivery and privacy.** Reverse delivery is direct best-effort, **not** the durable outbox:
  no mirror payload/text/bytes/base64/signature/prompt marker enters SQLite outbox/inbox/pending/
  queued rows or `Debug`; only cursor metadata is stored. A crash or ambiguous send can duplicate
  at-least-once or lose a message. Logs carry static event/status/reason/error kind/HTTP
  status/count/safe IDs only; never mirror text, captions, filenames, base64/bytes, tokens/
  passwords, project paths, or the full signatures. `SessionMessage`/`SessionFile` `Debug`
  redacts text/content/data/names; `TelegramClient::send_photo` validates positive chat ID,
  10 MiB bytes, 1024 UTF-16 caption, MIME-correct safe filename/part, and sanitizes API/transport
  errors. No additional schema, config, model, unit, or hardening changes; I1–I15 remain
  preserved. Historical P1.5/P1.7 pilot smoke was user-only/no-assistant; Issue #136 full-session
  mirror is implemented repository-side with host deployment pending an owner local-admin window
  and an expanded P1.8 mirror security review.

### 5.19 Session aliases and durable switch markers (Issue #125)

ADR-0007 §7 / P1.6 implements chat-scoped aliases, alias-aware navigation/status, and one
informational durable switch marker per successful state-changing event without additional
schema, model, unit, or voice changes; deployed on the target host in the 2027-01-02 P1.7 release
(`d1f1e43`/schema v10) with the P1.6 pilot checks completed:

- **Strict command parsing.** `ghost-link-core` adds `Command::Alias(String, Option<String>)`,
  `Command::Aliases`, and `Command::Unalias(String)` plus `CommandKind::Alias`/`Aliases`/`Unalias`,
  `as_str`, `argument`, and redacted `Debug`. Alias syntax is exactly
  `[a-z0-9][a-z0-9_-]{0,31}` (1–32 ASCII bytes, `is_valid_alias`); `/alias` requires a validated
  alias and optional validated session-ID target (max two tokens), `/aliases` accepts no
  arguments, `/unalias` requires one validated alias, and `/resume` continues accepting
  alias-shaped tokens (all aliases are valid session-ID tokens). Missing/invalid/extra/uppercase/
  leading-separator or malformed slash forms become static `CommandError` replies that never echo
  raw input; all three commands use the Message rate-limit stream (never Emergency). Help text,
  the scoped `BotCommand::default_commands()` menu, and parser/menu parity tests include
  `/alias`, `/aliases`, `/unalias`, and `/resume <alias|session-id>`.
- **Storage and validation.** Uses existing schema v10 `session_aliases` metadata APIs
  (`upsert_alias`, `resolve_alias`, `list_aliases`, `delete_alias`) with no schema changes.
  Aliases are chat-scoped, store the current trusted project config key (never a filesystem path),
  and are validated before saving or resolving: safe session ID, OpenCode `get_session` success
  (404/error static), non-archived session (`Session::is_archived`), and exact
  `location.directory` equality with the current trusted project's configured path (no
  canonicalization, no user-supplied paths, no missing location). Validation failures return static
  replies with no save and no binding change; alias commands are allowed during an active run
  because they never change the bound session. Store collisions, duplicates, and cross-project
  conflicts map to static refusals without raw store messages, paths, or titles; duplicate same
  alias/session is idempotent (`Alias already set`), replacing the alias of the same session
  updates it (`Alias updated`), and a new alias replies `Alias set: <alias> (<short-id>)`.

- **Commands.** `/alias <name>` assigns to the currently bound session after validation; with no
  bound session it replies with static `/resume`/`/new` or `/alias <name> <session-id>` guidance and
  saves nothing. `/alias <name> <session-id>` validates an unbound or bound valid session in the
  current trusted project and saves the alias without changing the binding. `/aliases` lists all
  aliases for the current chat across currently trusted projects with trusted project key, alias,
  and bounded short session ID (first 8 ASCII characters via `short_session_id`), sorted,
  capped at 50 with an omitted-count note, never exposing paths/titles/content/full IDs; empty and
  store-failure replies are static. `/unalias <name>` deletes one alias for the current chat and
  replies statically removed/not-found without changing the bound session; alias
  create/list/delete never emits a switch marker or outgrows the outbox.
- **`/resume <alias|session-id>`.** Resolves an alias first within the current chat and trusted
  project. If the argument is not an alias in the current project but is an alias in another
  project for this chat, it is rejected with a static alias-other-project reply and is never tried
  as a session ID; if no alias exists anywhere it is treated as a session ID as before. Alias
  precedence over a same-string session ID is documented and tested. All existing checks are
  preserved (active-run block on the bound session, current trusted project, `get_session`
  404/failure, exact `location.directory`, backend `active_sessions`, local active run,
  fail-closed errors); archived targets get a static unavailable reply. On success the daemon sets
  the session, calls mirror `request_recheck`, enqueues exactly one switch marker through the
  durable outbox, and then replies (including safe alias/ID display when present). Failures emit
  no marker and do not change binding.
- **Safe labels.** `/sessions` maps aliases for the current chat/project and renders
  `- <alias> (<short-id>) — <title>` when present, otherwise the existing full safe session ID
  plus title, preserving current marker, order/limit, title sanitization, and no paths; aliases
  from other projects are ignored. `/status` and `/help` show `Session: <alias> (<id>)` when the
  bound session has an alias for the chat's current trusted project, otherwise the existing
  `Session: <id>`/`none`, keeping live mirror state unchanged (`Mirror: disabled` only
  unbound, `Mirror: active` for a bound session in pult or bridge, or `Mirror: paused: session
  unavailable`) and never showing paths.
- **Switch markers.** Exact plain text `─── переключено на <project> / <label> ───`, where
  `<project>` is the trusted config key and `<label>` is the bound session's alias for the chat and
  project, else the bounded short ID (first 8 ASCII characters), else `none`. Markers are enqueued
  as plain-text `NewOutboxMessage::text` notifications through the existing durable outbox path
  (wake, retry, FIFO, terminal payload scrubbing) exactly once and before the command reply:
  successful `/project` to a different trusted project (session cleared, label `none`, plus mirror
  `request_recheck`; already-selected no-op emits none); successful `/resume` including explicit
  resume of the same session; successful `/new` and automatic pult session creation in
  `ensure_new_session` (emitted once inside `ensure_new_session`, before reply/prompt, so `/new`
  does not double-emit); and explicit `/mode pult|bridge` only when the mode actually differs
  (same-mode reply emits no marker; mode change does not change project/session). Failed, blocked,
  invalid, no-op, and alias CRUD/list commands emit no marker. The marker is informational
  Telegram text only: never sent to OpenCode/model, never included in prompts, captions, queued
  prompt rows, pending actions/forms, or inbox text; logs contain only static events and never
  marker text, project name, alias, or session label; terminal outbox rows retain no marker
  payload. Tests cover exact helper formatting (alias vs short ID vs `none`, no paths), every
  event/failure/no-op path, outbox rows appended before replies, FIFO/retry/dedupe/scrub behavior,
  alias/session precedence, and log/prompt/DB leak checks.

## 6. State and persistence

Run state machine:

```text
Idle ──▶ Running ⇄ AwaitingInput ──▶ Done
             │            │
             ├──▶ Failed  └──▶ Aborted
             └──▶ Aborted
```

SQLite schema v10 is implemented in `ghost-link-store` and deployed on the target host in the
2027-01-02 P1.7 release (`d1f1e43`; migrated from v9 with verified pre-v10 backup)
with stepwise `PRAGMA user_version`
migrations: `inbox` landed in Phase 2.1b, `chat_state` and `runs` in Phase 2.3a,
`pending_actions` plus `queued_prompts` in Phase 2.3c, Phase 3.1 adds Telegram message IDs and
permission request context to `pending_actions`, Phase 3.2 adds `pending_forms` plus
`pending_actions.form_id`/indexes, Phase 3.4a adds `chat_state.project_name` (selected trusted
project name; schema v6), Phase 4.2 adds `outbox` (schema v7), Phase 4.3a adds
`runtime_state` (schema v8), Issue #33 adds nullable `attachment_json` metadata columns to
`inbox`, `pending_actions`, and `queued_prompts` (schema v9; Issues #93/#94/#95 write v2 metadata
lists in the same columns for images/PDF/voice with legacy single-image object decoding and no
schema bump), and Issue #109 adds schema v10 (ADR-0007) metadata-only tables `chat_settings`,
`session_aliases`, and `bridge_cursors`. Phase 4.3.1, Phase 3.3 native draft
Stop, and Phase 4.4 add no schema
change (Phase 4.4 uses new numeric `runtime_state` keys `clean_shutdown`/`last_started_at`;
v1–v9 databases migrate in place without losing existing rows). The v9→v10 migration is
stepwise and transactional: file-backed databases create or reuse a verified pre-migration backup
at `<db_path>.pre-v10.bak` (mode `0600`, opened read-only to confirm schema 9, `quick_check`,
`integrity_check`, and matching row counts) before migrating; after applying schema changes the
store checks `quick_check`/`integrity_check`, preserves row counts for all existing tables, and
decodes all existing `attachment_json` rows (v2 lists and legacy v9 single-image objects) before
commit. Any failure rolls back to schema 9 and keeps the backup; in-memory test stores skip only
the file backup because no persistent file exists. Fresh databases create schema v10 directly and
already-v10 databases reopen idempotently without touching a backup. The target host migrated its
database from schema v8 to v9 in place on 2026-12-31 preserving rows (root-only backup
`/var/backups/ghostlink-4/ghost-link.db.pre-v9`; see the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md)), then migrated
v9→v10 on 2027-01-02 with verified pre-v10 backup
`/var/lib/ghostlink/ghost-link.db.pre-v10.bak`; schema v10 is the current deployed host schema
(see the [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md)). The schema step
itself added no daemon behavior; later repository issues use it without schema changes: ingress
rate limits (Issue #117/I15, §5.15), scoped command-menu lifecycle (Issue #119, §5.16),
pult/bridge `/mode` using `chat_settings` (Issue #121, §5.17), the bounded full-session mirror
using `bridge_cursors` metadata only (Issues #123/#136, §5.18), and session aliases/switch markers using
`session_aliases` metadata only (Issue #125, §5.19).

| Table | Purpose |
| --- | --- |
| `chat_state` | Implemented: `chat_id`, active `session_id` (nullable), selected trusted `project_name` (nullable, schema v6), `updated_at`; project selection and `/resume` update one column without clobbering the other, and project switch clears `session_id` atomically. Model selection lives in OpenCode session state and is not persisted in SQLite (no model fields in schema v10). |
| `inbox` | Implemented: unique `update_id`, payload reference, status (`received`, `dispatching`, `done`), timestamps, and nullable `attachment_json` safe media metadata (schema v9; v2 JSON list with legacy single-image object decode; never bytes/base64). Messages only; callbacks use their one-time pending action as the guard, and `stopped_message_generation` updates are handled directly with the active-run/chat check and per-run native-stop claim. Stale messages are marked `done` after the confirmation prompt/fail-closed path; the pending stale action holds the original text (or caption) and attachment metadata for confirmation. |
| `runs` | Implemented: `chat_id`, `session_id`, optional client `prompt_message_id`, `status` (`running`, `awaiting_input`, `done`, `failed`, `aborted`), timestamps; a partial unique index enforces one active run per session. Telegram status message ID and failure reason land later. |
| `pending_actions` | Implemented: short random key, `kind` (`busy_choice`, `permission_choice`, `permission_always_confirm`, `form_choice`, `stale_message`), `chat_id`, bound `from_id`, nullable `session_id`, locally stored `prompt_text` (empty for permission/form actions and captionless image actions; original message text or caption for `stale_message`), Telegram `message_id`, permission `request_id`/`action`/`resources` (JSON)/`save` (JSON), nullable `form_id`, nullable `attachment_json` safe media metadata list for busy/stale actions (schema v9; forbidden for permission/form actions), timestamps, nullable `consumed_at`; `Debug` redacts key, prompt text, permission resources/save, and attachment identifiers. One-time atomic take checks user/chat/TTL/expected kind; partial unique indexes allow one active permission action per request ID and one active form action per form ID; expiry claims and form invalidation consume actions atomically without touching busy-choice, permission, or stale rows unless explicitly targeted. Stale actions are listed/claimed on reconcile for expiry cleanup. |
| `pending_forms` | Implemented: durable form context keyed by `form_id`, bound to `session_id`/`chat_id`/`from_id`, storing title, fields JSON, current field index, accumulated answers JSON, status (`active`/`submitting`/`settled`/`cancelled`), timestamps, and latest prompt `message_id`; `Debug` redacts title, fields/descriptions/options, and answers. Terminal/submitting transitions clear content; atomic option/text answer methods validate bindings and option indices, consume the current action, insert the next action, and claim a single submission; Cancel/expiry/event/session invalidation methods return consumed actions/forms for keyboard cleanup. |
| `queued_prompts` | Implemented: local per-session queue with `chat_id`, `session_id`, `prompt_text`, reserved client `prompt_message_id`, integer `priority` (higher first), `created_at`, and nullable `attachment_json` safe media metadata list (schema v9; never bytes/base64); index `(session_id, priority DESC, id ASC)`; atomic dequeue deletes the claimed row. `Debug` redacts prompt text and attachment identifiers. |
| `outbox` | Implemented schema v7: durable outbound informational Telegram messages (`kind` text/HTML/document, payload/fallback BLOBs, parse mode, optional filename/caption, `purpose` notification/final_answer/run_notice, optional `run_id`, unique optional `dedupe_key`), delivery state (`pending`/`sending`/`done`/`failed`/`superseded`), attempts, `next_attempt_at`/timestamps in Unix ms, optional `sent_message_id`, and static `last_error_kind`. Payload/fallback/filename/caption are cleared on terminal statuses; `Debug` redacts content. Atomic enqueue/dedupe/batch, strict-FIFO claim, retry reschedule, done/failed scrub, startup recovery, HTML plain fallback conversion, document supersede+chunk insertion, and run-state/count queries are implemented. Offline-gap notices and P1.6 plain-text switch markers (§5.19) use this outbox; switch markers are enqueued before their command reply and use no dedupe key. |
| `runtime_state` | Implemented schema v8: `key` (validated 1–64 lowercase ASCII letters/digits/underscores), numeric `value`, `updated_at`; stores small non-content runtime markers: `last_poll_at` (Unix seconds), `clean_shutdown` (`0` running/unclean, `1` clean stop), and `last_started_at` (Unix ms). Migration v7→v8 preserves all existing tables/rows; migration v8→v9 adds only nullable `attachment_json` columns on `inbox`/`pending_actions`/`queued_prompts`; migration v9→v10 adds the three schema v10 metadata-only tables below and preserves all existing rows/tables. |
| `chat_settings` | Implemented schema v10 (Issue #109): `chat_id` primary key, `mode` (`pult` default or `bridge`, enforced by `CHECK`), `updated_at`; missing rows/new chats resolve to `Pult`; store `ChatMode` enum parse/set/get with upsert timestamps and corrupt-value rejection. Daemon `/mode` uses these APIs §5.17 (Issue #121); the scoped command-menu lifecycle is implemented in §5.16 (Issue #119). |
| `session_aliases` | Implemented schema v10 (Issue #109): `id`, `chat_id`, trusted `project_name` config key (not a path), validated `session_id`, lowercase `alias` matching `[a-z0-9][a-z0-9_-]{0,31}`, `created_at`, `UNIQUE(chat_id, alias)` and `UNIQUE(chat_id, session_id)`. Store APIs upsert/replace aliases for the same session/project, reject alias collisions and cross-project session moves, resolve by chat/project/alias, list sorted per chat, and delete by alias or session; cross-chat/cross-project lookups are isolated and corrupt rows fail as `InvalidData`. Daemon `/alias`, `/aliases`, `/unalias`, `/resume` alias resolution, `/sessions` labels, and `/status`/`/help`/switch-marker labels use these APIs in §5.19 (Issue #125). |
| `bridge_cursors` | Implemented schema v10 (Issue #109): composite primary key `(chat_id, session_id)`, optional bounded non-whitespace `last_message_id`, optional non-negative `last_created`, `updated_at`. Store APIs get/upsert/delete/reset with validation, per-chat and per-session isolation, and `InvalidData` rejection of corrupt stored values. The full-session mirror §5.18 (Issues #123/#136, ADR-0008) uses these APIs for session-aware bootstrap/resume/reset metadata only. |

Run transitions are defined by the pure state machine in `ghost-link-core::run` and enforced by the
store on update. The daemon wires commands, prompts, busy callbacks, `/cancel`, SSE
completion/failure/interruption events, and reconciliation on every SSE connect/reconnect to this
state. After a run reaches a terminal state and its outcome or notice is delivered, the daemon
atomically dequeues the next local queued prompt (if any), creates a new run with its reserved
client `prompt_message_id`, and calls `prompt` once with `delivery: queue`, `resume: true`. If that
queued prompt API call fails, the new run is marked `failed`, the user is notified, the prompt is
never retried automatically, and remaining queued prompts are left queued without starting a
runaway chain. `/cancel` clears queued prompts after a successful interrupt request. Callback
updates advance the offset only after handling; rejected callbacks are silent and acknowledged
immediately. Startup inbox replay remains future recovery work; a direct interactive send failure
leaves the inbox row `dispatching`, while informational replies are durably enqueued in the outbox
and retried without failing polling. Streaming draft previews are ephemeral in-memory state only:
they are never stored in SQLite, never logged, and are dropped on terminal finalization,
cancellation, or restart reconciliation. Final-answer delivery marks the run `done` only after
every outbox chunk or document row has been accepted by Telegram (outbox retries transient failures
and respects `retry_after`): an HTML parse/entity rejection converts that and subsequent chunks to
plain text without retrying HTML, and a permanently rejected document upload is atomically
superseded by chunked text. Outbox payloads and final-answer content are stored in SQLite only
while pending/in-flight and are scrubbed on terminal statuses; they are never logged. Permission
request resources/save rules are stored in `pending_actions` for the bounded TTL so the
confirmation UI and expiry task can act; they
are redacted in `Debug`, never logged, and cleared with the action lifecycle. Form title, fields,
options, and accumulated answers/free text are stored in `pending_forms` for the bounded TTL,
redacted in `Debug`, never logged, and cleared when the form is submitted, cancelled, expired, or
settled. A pending action is consumed before its chosen prompt or permission decision is
dispatched, and `reply_form`/`cancel_form` are called at most once per claimed form state, so a
crash in that narrow window can lose the action but never duplicate it; old inline keyboards are
removed best-effort with `editMessageReplyMarkup`, and reuse is rejected server-side by the
one-time key, kind check, and TTL. If `reply_permission` fails, the decision is not retried; a
reject-path failure still clears local sibling permission actions/keyboards, so an OpenCode
permission may remain pending until interrupt/expiry. If `reply_form` fails, no retry occurs and
local form state/keyboards are cleared; a form left in `submitting` by a crash is cleaned by
reconciliation without resubmitting, while stale OpenCode state may remain until the run
ends/cancels.

Phase 4.3.1 uses the existing `pending_actions`/`pending_forms` tables without migration. Its
store helper `invalidate_pending_permission_action_for_session` atomically consumes one
unconsumed permission action only when the key, kind, and session match (isolating busy, form,
stale, and other-session rows), while form invalidation reuses `invalidate_pending_form_for_event`
with the same terminal scrub and action cleanup as settlement events. Reconciliation persists the
same local action/form/TTL state as live events; server-pending entries recovered on startup or
SSE reconnect become normal pending rows, and server-absent local rows are consumed/cancelled
without backend calls. Because consumed permission request rows are retained, a request whose
reply failed is never re-shown or resubmitted automatically on later reconciliation passes; its
OpenCode state may remain pending until the run ends, is interrupted, or expires elsewhere. The
reconciliation ordering and fail-safe session behavior are specified in §5.10.

The database lives in a service-user-only directory (`0700` directory, `0600` database file). No
message text is written to logs; storage of conversation content is limited to what is required to
reconcile active work and deliver outbound messages.

## 7. Transport and backend decisions

All four Phase 0 planning decisions are accepted:

- **D1 — Build our own Rust daemon** ([ADR-0003](adr/0003-build-custom-rust-daemon.md)). We build
  `ghost-linkd` in this repository, with no adopt/fork of existing bots; evaluated bots are UX and
  design references only, not code sources.
- **D2 — Direct OpenCode V2 HTTP API** ([ADR-0004](adr/0004-direct-opencode-api-backend.md)). The
  daemon talks directly to the local OpenCode server HTTP API, pinned to OpenCode **2.7.0** for
  Phase 0.2–1.x through a thin own Rust adapter (HTTP + SSE). Open WebUI is excluded, and ACP
  (`opencode acp`) is a documented fallback only.
- **D3 — Outbound-only long polling** ([ADR-0005](adr/0005-telegram-long-polling-transport.md)). The
  Telegram transport is long polling with no Cloudflare Tunnel/Worker in the message path; the
  optional external heartbeat Worker remains Phase 5 for offline alerts.
- **D4 — Rust** ([ADR-0002](adr/0002-toolchain-and-dependency-policy.md)). Rust for the daemon, with
  `core` free of I/O, on the latest stable toolchain (currently 1.101.0) and edition 2024.

OpenCode 2.7.0 security baseline (shaped by the
[Phase 0.2 spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md) findings; caveats in the
[Security model](security.md#6-opencode-permission-baseline)): the baseline sets `opencode_api` and
`execute` to `deny`, denies `external_directory`, and relies on OS users/ACLs as the real boundary
(shell arguments outside the project did not trigger `external_directory`). The agent cannot
self-approve permissions through `opencode://`. `/api/event` is volatile and the default `serve`
experimental log does not replay (`events.persist=false`), so the daemon reconciles state through
read endpoints and reports the real state after restarts. Foreground `opencode serve` does not
auto-resume after a crash; `--service` auto-resume remains unverified. See
[ADR-0004](adr/0004-direct-opencode-api-backend.md) and
[Security model](security.md#6-opencode-permission-baseline).

## 8. Failure semantics summary

| Situation | Required behavior |
| --- | --- |
| Duplicate Telegram update | Ignored by unique `update_id`; no duplicate prompt. Duplicate callback delivery is rejected by the atomic pending-action take and never executes the action twice. |
| Ingress rate limit exceeded | Admitted message/callback update is checked after duplicate detection and before inbox/parse/backend/actions; over-limit updates advance the offset and are dropped with no inbox row or action. At most one static content-free warning per chat per 60 s is sent best-effort for message/emergency drops; callback drops are silent; `/cancel`/`/stop` use the independent Emergency bucket; album groups consume one Message token and denied groups are dropped without partial inbox rows. |
| Telegram command-menu sync/clear failure or timeout | Scoped to positive allowlisted owner chats only; bounded total timeout (5 s) per sync/clear; startup continues to `READY=1` and graceful shutdown still writes `clean_shutdown=1` and exits 0; logs only static counts/operation/error kind/API status without chat IDs, tokens, command content, or descriptions. A crash/SIGKILL can leave the scoped menu until the next daemon start or P1.7 fallback clear. |
| Replayed, wrong-user, wrong-kind, or expired callback | Rejected silently or answered with a generic "no longer available" message; no prompt/run/store mutation (expired rows are never taken). |
| Duplicate or redelivered `permission.asked` | Ignored when the request ID was already seen or an active action exists; no duplicate UI or decision. |
| Long permission content | Sent as a document before buttons; document upload failure shows no approval buttons, denies fail-closed, and notifies the chat. |
| Permission TTL expiry | Atomic expiry claim consumes the action and its session siblings in one transaction; sends `reject` once, removes stale keyboards best-effort, notifies the chat, and never retries automatically. |
| Permission reject / sibling clearing | Sends `reject` once; locally invalidates all other unconsumed permission actions for the session and removes their keyboards best-effort; later sibling callbacks are unavailable. |
| `permission.replied` event | Invalidates matching local pending permission actions (all session permissions for `reject`) and removes stale keyboards without sending another decision. |
| Form created for long content or without active run | Full form is sent as a document before controls; forms without an active run and duplicate form IDs are ignored; document/control delivery failure shows no answer buttons, cancels fail-safe once, and notifies the chat. |
| Form option/free-text answer | Callback keys are one-time, TTL-bounded, kind/user/chat/session/form-checked, and option indices are validated against stored options; free text is accepted only for the owner-bound active field that allows it; option-only text gets a reminder; final answers call `reply_form` once with no automatic retry. |
| Form cancel / TTL expiry | Atomic claim consumes the form and all form actions in one transaction; `cancel_form` is sent once with no retry, stale keyboards are removed best-effort, and the chat is notified. |
| `form.replied` / `form.cancelled` event | Invalidates local pending form state/actions for that form ID and removes stale keyboards without calling OpenCode. |
| Startup / SSE reconnect open confirmations | Reconcile pending permissions/forms for relevant safe-ID sessions (active runs, local permission actions, active forms; deduplicated, capped at 64) via single-attempt session reads. Local unconsumed actions/active forms absent from server pending sets are invalidated/cancelled with expiry tasks aborted and keyboards removed best-effort, without `reply_permission`/`cancel_form` calls. Server-pending entries unknown locally go through the normal full escaped UI/document-before-buttons, TTL, owner/private/active-run, and fail-closed delivery flow; seen/consumed permissions and known active/submitting/terminal forms are never recreated, reset, or resubmitted; local progress and Always/sibling state are preserved on repeated passes. |
| OpenCode pending-permission/form read failure or malformed response | Fail safe per session: existing local actions/forms and keyboards are kept untouched (no invalidation, recreation, approval, rejection, answer, or cancellation from missing data), only static session IDs/error kinds/statuses are logged, other sessions still reconcile, and existing local expiry/resume reconciliation continues. |
| Streaming text/tool event | Active-run sessions update an in-memory preview throttled to >= 1 second with a short safe tool line and <= 4096 UTF-16 truncation; malformed/unknown/other-session/duplicate/stale events are ignored without content logs. |
| Draft send failure | Non-fatal: logged with static error kind/code only; the run continues, pending previews are not retried until content changes, and final delivery is unaffected. |
| Run terminal / cancel / next run / reconcile | Pending draft task is aborted and awaited so it cannot race the final normal message or next run; drafts are ephemeral and never persisted. |
| `/cancel` (`/stop`) | Requests OpenCode interrupt (`resume=false`), clears queued prompts on success, and marks the run `aborted` only after the interrupted event or reconciliation confirms it; terminal finalization clears pending permission and form UI. |
| `/project <name>` with unknown/path-like name | Safe reply pointing to `/projects`; no path echoed, no state change, and no OpenCode call. |
| `/project <name>` during active run | Blocked with a `/cancel` hint; selected project and session mapping unchanged; no OpenCode call. |
| `/resume <session-id>` | Safe ID validation; blocked during active current run or active target; requires exact current trusted project location; fails closed if active state cannot be verified; stores the mapping only and never prompts/retries. |
| `/sessions` | Read-only (works during active run); queries exact trusted directory, filters mismatched locations/unsafe IDs, sanitizes titles, and returns a concise error without leaking paths/titles on backend failure. |
| `/models` | Read-only (works during active run); lists enabled chat models for the exact trusted project directory, deduplicated/sorted/capped/sanitized, marks the current model when session lookup succeeds, and returns safe none/error replies without paths or raw metadata logging. |
| `/model <provider/model[#variant]>` | Validates syntax (single optional `#variant`, `default` resets); requires current trusted project and session mapping; blocks active runs; verifies exact session location and exact enabled catalog match for the trusted project; validates named variants against advertised catalog variants; calls `POST /api/session/{id}/model` once with no automatic retry; unknown/disabled/mismatched models, unavailable variants, and API errors are refused with static replies and no local model persistence. |
| `/variant <name>` | Validates syntax (`default` resets); requires current trusted project, session mapping, no active run, matching session location, and a valid selected model present in the enabled project catalog; named variants must be advertised by that model; unavailable variants get a bounded sorted available-variants reply and no backend write; calls `POST /api/session/{id}/model` once with the same model and selected/omitted variant, no automatic retry, and static logs/replies. |
| `/status` model lookup | Online with session fetches `GET /api/session/{id}` for `provider/model[#variant]` (including `#default` when reported); reports `none` when no session/model is reported and `unavailable` on lookup failure, offline backend, or invalid model data, without failing the other status lines or logging model values. |
| Crash after inbox write | Update is processed after restart if not yet dispatched; otherwise left for user decision. |
| Crash or timeout during prompt dispatch | Run is not retried automatically; user is asked. |
| SSE stream disconnect | Reconnect with backoff and jitter; reconcile run state and open permissions/forms through the API (§5.10). |
| OpenCode server restart | Reconnect and reconcile; show real status, never invent completion. |
| Telegram 429 or network loss | Durable outbox respects normalized `retry_after` without early retry; network loss/timeouts/5xx retry with bounded exponential backoff+jitter; rows persist in SQLite while pending. Informational responses may duplicate after an ambiguous timeout or crash after send; actions/approvals are never outboxed or retried. |
| Outbox permanent failure | Non-retryable 4xx marks the row `failed` and scrubs payload; a final-answer failure marks the run `Failed` and enqueues one terminal notice without replaying the prompt; standalone notifications are logged with static error metadata only. |
| Outbox restart recovery | Startup worker resets interrupted `sending` rows to `pending` due immediately and resumes pending rows; final answer rows use deterministic dedupe keys and reconciliation skips already-queued final answers. |
| HTML parse rejection / document upload rejection | 400 HTML parse/entity/tag rejection converts current and remaining final-answer chunks to plain text immediately; permanent document rejection atomically supersedes the document with chunked fallback rows; transient failures retry instead of falling back. |
| Interactive keyboard/document/callback/draft send failure | Busy/permission/form UI, cleanup edits, callback answers, and drafts stay direct with no automatic outbox retry; fail-closed approval/form semantics and one-time TTL actions remain unchanged. Stale-message confirmation document/button send failures discard fail-closed (consume/avoid the action) and enqueue a notice; the inbox row completes and no stale message executes. |
| Incoming image attachment or album (photos or JPEG/PNG/WebP image documents; max 10 MiB per image, 10 items / 30 MiB total per album) | Metadata parsed only after allowlist/private admission; `media_group_id` albums collected in memory with 750 ms idle / 3 s max debounce, 10-item flush, same-chat non-album flush, `message_id` ordering, 1 s pending poll timeout, inbox-before-ack for I15-admitted items (I15-dropped items are acknowledged without inbox rows), duplicate suppression without token consumption, and no restart replay. Captions become prompt text (combined or static fallback), slash captions never run commands, media messages bypass free-text form routing. All-item download/getFile/file-path/size/magic/MIME validation runs atomically only at dispatch (fresh/confirmed/queued) with per-item/total caps, no redirects, and no retry; static polite refusals for unsupported media, over-limit counts/sizes, download failures, and unknown/mismatched magic. Only safe metadata lists are persisted (schema v9 v2 JSON with legacy decode) and redacted in Debug; logs never contain `file_id`, filename, caption, base64, token, or error descriptions. |
| Stale Telegram message update (`message.date` older than `stale_message_secs`) | Not parsed or executed; creates a durable one-time TTL `stale_message` action, shows the full escaped content (document before buttons when long) with `sa:` Send anyway / `sd:` Discard, and marks the inbox row done. Stale images/albums show full caption or placeholders (`(image attachment)` / `(image album, N images)`) plus MIME/size metadata and re-download only at confirmed dispatch with safe failure notices; discard/expiry discard without download. Confirm dispatches the stored original once via the normal fresh path (commands, busy/queue, current free-text form, or image prompt); discard has no backend effect; expired/wrong-user/group/replayed callbacks answer unavailable and never execute; expiry is rejected lazily and cleared on reconcile without automatic execution. |
| Laptop sleep or long offline gap | The first successful poll records `last_poll_at` in `runtime_state`; a strict >24-hour gap enqueues one deduplicated outbox notice per allowlisted private chat that Telegram may have dropped updates, then advances contact. First start, <=24-hour gaps, and failed polls do not report; stale messages that still arrive require confirmation. While runs are active, a best-effort `systemd-inhibit` sleep lock is held and released on idle/shutdown. Lid close/power loss are handled by the OS; on wake reconnect, reconciliation, stale confirmation, and gap reporting apply. Polkit may deny sleep inhibition under the hardened unit; that is logged sanitized and never blocks runs. |
| New `type=user`/finalized `type=assistant` message in any bound session (full-session mirror §5.18, ADR-0008) | Single bounded poll worker per allowlisted chat with a bound session in both `pult` and `bridge`, global `max_concurrent_mirrors` semaphore, per-chat `[bridge] mirror_poll_ms` cadence and 1/2/4/8/15 s backoff; session-aware `bridge_cursors` metadata unchanged (bootstrap newest mirrorable user/assistant or empty marker without history replay, session-switch reset, restart resume); selection user+assistant, other types ignored; user text/images kept bounded (JPEG/PNG/WebP, MIME+magic, ≤4, ≤10 MiB decoded, base64 cap) with user signature; assistant only finalized non-empty visible text via `assistant_text()`, absent `finish` stops cycle without cursor advance and retries, empty/tool-only finalized skipped/advanced, HTML-escaped/chunked ≤4000 UTF-16 with distinct assistant signature last chunk only, no assistant images; Telegram-origin user echo skipped and all assistant entries until next user skipped by nearest-preceding-user origin dedupe so outbox final answer arrives once, TUI-origin assistant mirrored once; bounded OpenCode message pagination (≤200/page, order on first page only, cursor pages omit order and keep same optional type, opaque cursor, ≤4 message pages + ≤4 older origin-lookup pages on the same unfiltered cursor chain with only user nodes retained per cycle), unknown/orphan origin fail-safe skipped with static reason+cursor advance; exact session/project availability check with one static pause notice in either mode and explicit resume only; direct best-effort `sendMessage`/`sendPhoto` (never durable outbox); cursor persisted only after delivered/permanently skipped; no content/base64/signature/marker/path in SQLite/logs/`Debug`. Transient/ambiguous sends can duplicate at-least-once and a crash can lose an in-flight message; unavailable sessions pause until explicit `/resume`, `/new`, or `/mode`; mirroring is owner-authorized outbound content from the bound session only; host deploy for Issue #136 pending owner local-admin window. |
| systemd notify/watchdog failure or hung daemon | Minimal datagram `sd_notify` with static one-time error logging; `READY=1` only after startup is ready; `WATCHDOG=1` at bounded `WATCHDOG_USEC/3` interval; unit `WatchdogSec=60`/`Restart=on-failure`. Notifications never fail the daemon or a run and never bypass authorization/confirmation invariants. A hung daemon is restarted by systemd, then reconciles persisted state on startup. |
| SIGTERM/SIGINT graceful shutdown vs crash (`kill -9`) | Signal cancels poll/event loops and backoffs, stops inhibitor/outbox/watchdog tasks, persists clean marker `1`, and exits 0; a crash/SIGKILL cannot set the marker and leaves `clean_shutdown=0`. Pending outbox rows and active runs persist; restart reconciles runs/open confirmations and enqueues one deduplicated content-free restart notice per allowlisted private chat. A crash in the narrow window after startup marker update but before `READY=1` may notify once. |
| Active-run sleep inhibition unavailable | Best-effort `systemd-inhibit` with cleared child environment, piped stdin, `/dev/null` output; spawn errors/early exits logged once with static kind/status and retried only on the next idle→active transition; release/reap on idle/shutdown. Without a working inhibitor the laptop may sleep during a run, which recovery handles via reconnect/reconciliation, stale confirmation, and >24h gap reporting. |
| Unauthorized user or group chat | Silent drop before parsing; no agent action. |

## 9. Decisions

All Phase 0 planning decisions are accepted. No planning decision remains open.

| ID | Decision | Choice | Status |
| --- | --- | --- | --- |
| D1 | Adopt/fork an existing bot or build from scratch | Build our own Rust daemon; borrow UX ideas only | Accepted — [ADR-0003](adr/0003-build-custom-rust-daemon.md) |
| D2 | Agent backend | Direct OpenCode V2 HTTP API (pinned 2.7.0), thin Rust adapter; Open WebUI excluded | Accepted — [ADR-0004](adr/0004-direct-opencode-api-backend.md) |
| D3 | Telegram transport | Outbound-only long polling | Accepted — [ADR-0005](adr/0005-telegram-long-polling-transport.md) |
| D4 | Implementation language | Rust, latest stable (1.101.0), edition 2024 | Accepted — [ADR-0002](adr/0002-toolchain-and-dependency-policy.md) |

Each accepted decision is recorded as an ADR. The next ADR number is 0006. See
[`docs/adr/README.md`](adr/README.md) for the index, statuses, and template.
