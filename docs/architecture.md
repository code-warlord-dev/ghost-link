# Architecture

> **Status:** target design, pre-alpha. The daemon runtime now has configuration, redacted logging,
> the Telegram Bot API adapter, SQLite schema v8 persistence (`inbox`, `chat_state` with selected
> trusted project, `runs`, `pending_actions`, `pending_forms`, `queued_prompts`, `outbox`,
> `runtime_state`), a single-instance
> lock, and concurrent Telegram long polling plus OpenCode SSE subscription with
> reconnect/reconciliation for `/new`, `/projects`, `/project <name>`, `/sessions`,
> `/resume <session-id>`, `/models`, `/model <provider/model>`, plain-text prompts, `/status`,
> `/cancel` (`/stop`), busy-session Queue /
> Interrupt-and-send buttons, one-time TTL pending actions, local queued prompts, final answer
> delivery with safe Markdown→Telegram HTML, plain fallback, UTF-16 splitting, and document
> delivery for long output, OpenCode permission confirmations with full content/document fallback,
> Always-rule preview, session-wide reject sibling cleanup, expiry auto-deny, and stale keyboard
> removal, OpenCode form/question handling with escaped HTML/document fallback, option buttons,
> multi-field durable state, free-text answers, Cancel, expiry cancellation, and settlement-event
> cleanup, and trusted project/session/model context with config-only project selection,
> project-scoped session listing/resume and model catalog/selection, and richer `/status` context
> with project/session/model/pending counts, and Phase 4.1 throttled ephemeral streaming drafts
> (`sendMessageDraft` private chats only) with short sanitized tool-call status lines, and Phase
> 4.2 durable Telegram outbox delivery for replies, notices, and final answers with `retry_after`
> handling on HTTP 429, bounded retry backoff for network/5xx failures, startup recovery, and
> payload scrubbing, and Phase 4.3a stale-message confirmation (`Send anyway` / `Discard`, full
> content before buttons, one-time TTL pending actions, long-content documents) plus >24-hour
> offline gap reporting through the outbox with durable `runtime_state` polling markers
> (mock-tested). Native draft Stop remains pending. `ghost-link-core`
> has the pure run state machine and callback/command ingress rules, and the
> `ghost-link-opencode` HTTP/SSE adapter with session/model read and model-selection methods is
> fixture/mock-tested. Phase 0 is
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
- Voice messages, a web dashboard, or a browser chat UI.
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
   chat. Anything else is dropped before command parsing; logs never contain message text. An
   admitted message whose `message.date` is older than `timeouts.stale_message_secs` is not parsed
   or executed: it goes to the stale-message confirmation flow (§5.9) before any command, form,
   busy, or prompt handling.
3. The update is written to `inbox` with its unique `update_id`. Only then is the Telegram offset
   confirmed, and only then is it dispatched. Duplicate `update_id` values are ignored.
4. `core` resolves the chat's selected trusted project name (or the first sorted default) and
   session from `chat_state`; the selected model lives in OpenCode session state (`/model` updates
   it), and only trusted config paths are handed to OpenCode.
5. If a run is already active for the session, the user is offered **Queue** or **Interrupt and send**
   buttons; the core never starts a second concurrent run for the session.
6. Otherwise a run is persisted as `Running` and the prompt is sent to the OpenCode session.
7. While the run is active, OpenCode streaming text/tool events update a throttled ephemeral
   Telegram draft preview (Phase 4.1, §5.5). Large diffs, logs, and final answers above the
   document threshold are sent as documents.
8. On successful completion the final answer is enqueued in the durable outbox as deduplicated
   rows (safe HTML chunks with plain fallbacks, or a Markdown document for very long answers).
   Pending draft updates are aborted first. The run moves to `Done` only after every final-answer
   row is accepted by Telegram (or its fallback chunks are accepted), then permission/form UI is
   cleared and the next queued prompt may start. Failed/aborted runs enqueue a terminal notice and
   move to `Failed`/`Aborted`; any next queued prompt starts after that notice reaches a terminal
   state.

Phase 2.3c implements steps 1–8 for text commands and prompts, including busy-session inline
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
   scrubbed from errors). Returned catalog IDs/provider IDs must be safe and bounded. The reply
   lists only enabled (`enabled != false`) chat models, deduplicated and sorted by provider ID then
   model ID, with sanitized/truncated display names and at most 30 lines plus a count/hint when
   truncated. When the current session belongs to the project and its session lookup succeeds, the
   matching model is marked `(current)`. Listing is read-only and allowed during an active run;
   empty catalogs and backend errors get concise static replies.
8. `/model <provider/model>` accepts only the validated `provider/model` syntax (provider IDs are
   bounded ASCII letters/digits/`.`, `_`, `-`; model IDs also allow `/`, `:`, `@`, splitting at the
   first `/`). It requires a current trusted project and stored session mapping, blocks while the
   current session has an active run, fetches `GET /api/session/{id}` and requires an exact match
   between the session location and the trusted project path (missing/mismatched location fails
   closed), then fetches the project catalog and requires an exact match on enabled `providerID` +
   `modelID`. On a match it calls `POST /api/session/{id}/model` once with
   `{"model":{"id":<modelID>,"providerID":<providerID>}}` (no variant), expecting `204`; errors and
   validation failures get static replies and are never retried automatically. No model state is
   written to SQLite: the selection lives in the OpenCode session, so the schema stays v6 and
   `/status` reads it back via `GET /api/session/{id}`.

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
   controller snapshot. Drafts use the positive run ID as a distinct positive `draft_id` and only
   target the run owner's positive private chat. Send failures are logged with static error
   kind/code only and never fail SSE handling, polling, or final delivery.
4. Drafts are ephemeral and exist only in memory (never written to SQLite, never logged). Pending
   drafts are aborted and awaited before a terminal run's final answer/notice, on `/cancel` or
   successful interrupt requests, before the next queued run starts, and stale streaming state is
   dropped during reconciliation. The final answer invariant is unchanged: `sendMessageDraft` is
   never a final answer; every completed run still delivers through normal `sendMessage` (safe
   HTML/plain fallback, chunks) or `sendDocument` via the durable outbox final-answer rows from
   `send_assistant_answer` (§5.8). Permission and form UI messages remain separate direct messages.
   Native draft Stop (`can_stop` / `stopped_message_generation`) remains Phase 3.3 pending.

### 5.6 Cancellation

`/cancel` (with `/stop` as an alias) requests interruption of the active run through OpenCode's
interrupt endpoint. The run moves to `Aborted` only after the backend confirms or state
reconciliation proves it stopped. Pending streaming drafts are stopped when cancellation succeeds
and again on terminal finalization.

### 5.7 Restart, sleep, and reconciliation

- On startup the daemon reconciles active runs and open confirmations with the OpenCode API before
  serving new work. The event stream is not assumed to replay missed events: `/api/event` is
  volatile, and the experimental log does not replay under default `opencode serve`
  (`events.persist=false`), verified in the
  [Phase 0.2 spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md). Reconciliation uses read
  endpoints (active sessions, messages, pending permissions/forms).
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

## 6. State and persistence

Run state machine:

```text
Idle ──▶ Running ⇄ AwaitingInput ──▶ Done
             │            │
             ├──▶ Failed  └──▶ Aborted
             └──▶ Aborted
```

SQLite schema v8 is implemented in `ghost-link-store` with stepwise `PRAGMA user_version`
migrations: `inbox` landed in Phase 2.1b, `chat_state` and `runs` in Phase 2.3a,
`pending_actions` plus `queued_prompts` in Phase 2.3c, Phase 3.1 adds Telegram message IDs and
permission request context to `pending_actions`, Phase 3.2 adds `pending_forms` plus
`pending_actions.form_id`/indexes, Phase 3.4a adds `chat_state.project_name` (selected trusted
project name; schema v6), Phase 4.2 adds `outbox` (schema v7), and Phase 4.3a adds
`runtime_state` (schema v8) (v1–v7 databases migrate in place without losing existing rows):

| Table | Purpose |
| --- | --- |
| `chat_state` | Implemented: `chat_id`, active `session_id` (nullable), selected trusted `project_name` (nullable, schema v6), `updated_at`; project selection and `/resume` update one column without clobbering the other, and project switch clears `session_id` atomically. Model selection lives in OpenCode session state and is not persisted in SQLite (no model fields in schema v8). |
| `inbox` | Implemented: unique `update_id`, payload reference, status (`received`, `dispatching`, `done`), timestamps. Messages only; callbacks use their one-time pending action as the guard. Stale messages are marked `done` after the confirmation prompt/fail-closed path; the pending stale action holds the original text for confirmation. |
| `runs` | Implemented: `chat_id`, `session_id`, optional client `prompt_message_id`, `status` (`running`, `awaiting_input`, `done`, `failed`, `aborted`), timestamps; a partial unique index enforces one active run per session. Telegram status message ID and failure reason land later. |
| `pending_actions` | Implemented: short random key, `kind` (`busy_choice`, `permission_choice`, `permission_always_confirm`, `form_choice`, `stale_message`), `chat_id`, bound `from_id`, nullable `session_id`, locally stored `prompt_text` (empty for permission/form actions; original message text for `stale_message`), Telegram `message_id`, permission `request_id`/`action`/`resources` (JSON)/`save` (JSON), nullable `form_id`, timestamps, nullable `consumed_at`; `Debug` redacts key, prompt text, and permission resources/save. One-time atomic take checks user/chat/TTL/expected kind; partial unique indexes allow one active permission action per request ID and one active form action per form ID; expiry claims and form invalidation consume actions atomically without touching busy-choice, permission, or stale rows unless explicitly targeted. Stale actions are listed/claimed on reconcile for expiry cleanup. |
| `pending_forms` | Implemented: durable form context keyed by `form_id`, bound to `session_id`/`chat_id`/`from_id`, storing title, fields JSON, current field index, accumulated answers JSON, status (`active`/`submitting`/`settled`/`cancelled`), timestamps, and latest prompt `message_id`; `Debug` redacts title, fields/descriptions/options, and answers. Terminal/submitting transitions clear content; atomic option/text answer methods validate bindings and option indices, consume the current action, insert the next action, and claim a single submission; Cancel/expiry/event/session invalidation methods return consumed actions/forms for keyboard cleanup. |
| `queued_prompts` | Implemented: local per-session queue with `chat_id`, `session_id`, `prompt_text`, reserved client `prompt_message_id`, integer `priority` (higher first), `created_at`; index `(session_id, priority DESC, id ASC)`; atomic dequeue deletes the claimed row. `Debug` redacts prompt text. |
| `outbox` | Implemented schema v7: durable outbound informational Telegram messages (`kind` text/HTML/document, payload/fallback BLOBs, parse mode, optional filename/caption, `purpose` notification/final_answer/run_notice, optional `run_id`, unique optional `dedupe_key`), delivery state (`pending`/`sending`/`done`/`failed`/`superseded`), attempts, `next_attempt_at`/timestamps in Unix ms, optional `sent_message_id`, and static `last_error_kind`. Payload/fallback/filename/caption are cleared on terminal statuses; `Debug` redacts content. Atomic enqueue/dedupe/batch, strict-FIFO claim, retry reschedule, done/failed scrub, startup recovery, HTML plain fallback conversion, document supersede+chunk insertion, and run-state/count queries are implemented. Offline-gap notices use this outbox with per-incident dedupe keys. |
| `runtime_state` | Implemented schema v8: `key` (validated 1–64 lowercase ASCII letters/digits/underscores), numeric `value`, `updated_at`; stores small non-content runtime markers such as `last_poll_at` (Unix seconds). Migration v7→v8 preserves all existing tables/rows. |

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
| Streaming text/tool event | Active-run sessions update an in-memory preview throttled to >= 1 second with a short safe tool line and <= 4096 UTF-16 truncation; malformed/unknown/other-session/duplicate/stale events are ignored without content logs. |
| Draft send failure | Non-fatal: logged with static error kind/code only; the run continues, pending previews are not retried until content changes, and final delivery is unaffected. |
| Run terminal / cancel / next run / reconcile | Pending draft task is aborted and awaited so it cannot race the final normal message or next run; drafts are ephemeral and never persisted. |
| `/cancel` (`/stop`) | Requests OpenCode interrupt (`resume=false`), clears queued prompts on success, and marks the run `aborted` only after the interrupted event or reconciliation confirms it; terminal finalization clears pending permission and form UI. |
| `/project <name>` with unknown/path-like name | Safe reply pointing to `/projects`; no path echoed, no state change, and no OpenCode call. |
| `/project <name>` during active run | Blocked with a `/cancel` hint; selected project and session mapping unchanged; no OpenCode call. |
| `/resume <session-id>` | Safe ID validation; blocked during active current run or active target; requires exact current trusted project location; fails closed if active state cannot be verified; stores the mapping only and never prompts/retries. |
| `/sessions` | Read-only (works during active run); queries exact trusted directory, filters mismatched locations/unsafe IDs, sanitizes titles, and returns a concise error without leaking paths/titles on backend failure. |
| `/models` | Read-only (works during active run); lists enabled chat models for the exact trusted project directory, deduplicated/sorted/capped/sanitized, marks the current model when session lookup succeeds, and returns safe none/error replies without paths or raw metadata logging. |
| `/model <provider/model>` | Validates syntax; requires current trusted project and session mapping; blocks active runs; verifies exact session location and exact enabled catalog match for the trusted project; calls `POST /api/session/{id}/model` once with no automatic retry; unknown/disabled/mismatched models and API errors are refused with static replies and no local model persistence. |
| `/status` model lookup | Online with session fetches `GET /api/session/{id}` for `provider/model[#variant]`; reports `none` when no session/model is reported and `unavailable` on lookup failure, offline backend, or invalid model data, without failing the other status lines or logging model values. |
| Crash after inbox write | Update is processed after restart if not yet dispatched; otherwise left for user decision. |
| Crash or timeout during prompt dispatch | Run is not retried automatically; user is asked. |
| SSE stream disconnect | Reconnect with backoff and jitter; reconcile run state through the API. |
| OpenCode server restart | Reconnect and reconcile; show real status, never invent completion. |
| Telegram 429 or network loss | Durable outbox respects normalized `retry_after` without early retry; network loss/timeouts/5xx retry with bounded exponential backoff+jitter; rows persist in SQLite while pending. Informational responses may duplicate after an ambiguous timeout or crash after send; actions/approvals are never outboxed or retried. |
| Outbox permanent failure | Non-retryable 4xx marks the row `failed` and scrubs payload; a final-answer failure marks the run `Failed` and enqueues one terminal notice without replaying the prompt; standalone notifications are logged with static error metadata only. |
| Outbox restart recovery | Startup worker resets interrupted `sending` rows to `pending` due immediately and resumes pending rows; final answer rows use deterministic dedupe keys and reconciliation skips already-queued final answers. |
| HTML parse rejection / document upload rejection | 400 HTML parse/entity/tag rejection converts current and remaining final-answer chunks to plain text immediately; permanent document rejection atomically supersedes the document with chunked fallback rows; transient failures retry instead of falling back. |
| Interactive keyboard/document/callback/draft send failure | Busy/permission/form UI, cleanup edits, callback answers, and drafts stay direct with no automatic outbox retry; fail-closed approval/form semantics and one-time TTL actions remain unchanged. Stale-message confirmation document/button send failures discard fail-closed (consume/avoid the action) and enqueue a notice; the inbox row completes and no stale message executes. |
| Stale Telegram message update (`message.date` older than `stale_message_secs`) | Not parsed or executed; creates a durable one-time TTL `stale_message` action, shows the full escaped content (document before buttons when long) with `sa:` Send anyway / `sd:` Discard, and marks the inbox row done. Confirm dispatches the stored original once via the normal fresh path (commands, busy/queue, or current free-text form); discard has no backend effect; expired/wrong-user/group/replayed callbacks answer unavailable and never execute; expiry is rejected lazily and cleared on reconcile without automatic execution. |
| Laptop sleep or long offline gap | The first successful poll records `last_poll_at` in `runtime_state`; a strict >24-hour gap enqueues one deduplicated outbox notice per allowlisted private chat that Telegram may have dropped updates, then advances contact. First start, <=24-hour gaps, and failed polls do not report; stale messages that still arrive require confirmation. |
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
