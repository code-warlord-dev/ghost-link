# Architecture

> **Status:** target design, pre-alpha. The daemon runtime now has configuration, redacted logging,
> the Telegram Bot API adapter, SQLite schema v3 persistence (`inbox`, `chat_state`, `runs`,
> `pending_actions`, `queued_prompts`), a single-instance lock, and concurrent Telegram long polling
> plus OpenCode SSE subscription with reconnect/reconciliation for `/new`, plain-text prompts,
> `/status`, `/cancel` (`/stop`), busy-session Queue / Interrupt-and-send buttons, one-time TTL
> pending actions, local queued prompts, and final answer delivery with safe Markdown→Telegram HTML,
> plain fallback, UTF-16 splitting, and document delivery for long output (mock-tested); streaming
> and permission confirmations remain pending. `ghost-link-core` has the pure run state
> machine and callback/command ingress rules, and the `ghost-link-opencode` HTTP/SSE adapter with
> read methods is fixture/mock-tested. Phase 0 is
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
      │ outbound only: getUpdates / sendMessage / editMessageDraft / sendDocument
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
   chat. Anything else is dropped before command parsing; logs never contain message text.
3. The update is written to `inbox` with its unique `update_id`. Only then is the Telegram offset
   confirmed, and only then is it dispatched. Duplicate `update_id` values are ignored.
4. `core` resolves the chat's project, session, and model from `chat_state`.
5. If a run is already active for the session, the user is offered **Queue** or **Interrupt and send**
   buttons; the core never starts a second concurrent run for the session.
6. Otherwise a run is persisted as `Running` and the prompt is sent to the OpenCode session.
7. Progress is rendered to Telegram (streaming drafts remain Phase 4). Large diffs, logs, and final
   answers above the document threshold are sent as documents.
8. On completion the run moves to `Done`, `Failed`, or `Aborted`; the final answer is delivered with
   safe HTML formatting in budgeted chunks, or as a Markdown document for very long answers, and the
   chat returns to idle.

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
12,000 UTF-16 units are sent as `ghostlink-response.md` with a short caption; if the upload fails,
delivery falls back to chunked formatting. Streaming drafts, the outbox, and permission
confirmations remain later work.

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

### 5.3 Cancellation

`/cancel` (with `/stop` as an alias) requests interruption of the active run through OpenCode's
interrupt endpoint. The run moves to `Aborted` only after the backend confirms or state
reconciliation proves it stopped.

### 5.4 Restart, sleep, and reconciliation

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
- Messages older than a configured threshold (based on Telegram `message.date`) are not executed
  silently after wake-up; the user is asked to confirm.
- If the daemon was offline for more than 24 hours, Telegram may have dropped updates; the bot
  reports that gap after reconnecting.
- Outbox entries retry with backoff and respect Telegram `retry_after` on HTTP 429.

## 6. State and persistence

Run state machine:

```text
Idle ──▶ Running ⇄ AwaitingInput ──▶ Done
             │            │
             ├──▶ Failed  └──▶ Aborted
             └──▶ Aborted
```

SQLite schema v3 is implemented in `ghost-link-store` with stepwise `PRAGMA user_version`
migrations: `inbox` landed in Phase 2.1b, `chat_state` and `runs` in Phase 2.3a, and
`pending_actions` plus `queued_prompts` in Phase 2.3c (v1 and v2 databases migrate in place without
losing existing rows). `outbox` lands in a later phase:

| Table | Purpose |
| --- | --- |
| `chat_state` | Implemented: `chat_id`, active `session_id` (nullable), `updated_at`; selected project/model land later. |
| `inbox` | Implemented: unique `update_id`, payload reference, status (`received`, `dispatching`, `done`), timestamps. Messages only; callbacks use their one-time pending action as the guard. |
| `runs` | Implemented: `chat_id`, `session_id`, optional client `prompt_message_id`, `status` (`running`, `awaiting_input`, `done`, `failed`, `aborted`), timestamps; a partial unique index enforces one active run per session. Telegram status message ID and failure reason land later. |
| `pending_actions` | Implemented: short random key, `kind` (for example `busy_choice`), `chat_id`, bound `from_id`, nullable `session_id`, locally stored `prompt_text`, `created_at`, `expires_at`, nullable `consumed_at`; `Debug` redacts key and prompt text. One-time atomic take checks user/chat/TTL (`expires_at > now`) and records `consumed_at`. |
| `queued_prompts` | Implemented: local per-session queue with `chat_id`, `session_id`, `prompt_text`, reserved client `prompt_message_id`, integer `priority` (higher first), `created_at`; index `(session_id, priority DESC, id ASC)`; atomic dequeue deletes the claimed row. `Debug` redacts prompt text. |
| `outbox` | Outbound Telegram messages, retry state, next attempt time, idempotency metadata. |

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
immediately. Startup inbox replay and the outbox are later-phase work: on a `sendMessage` failure
the inbox row stays `dispatching` until recovery support lands. If Telegram delivery of a final
answer fails, the run stays active and delivery is retried by the next reconciliation; a crash
after a final answer is sent but before the run is marked `done` can resend that informational answer
on reconciliation (outbox/idempotency lands in Phase 4). Final-answer delivery marks the run `done`
only after every chunk or the document has been accepted by Telegram: an HTML parse/entity rejection
falls back to plain text for that and subsequent chunks without retrying HTML, and a failed document
upload falls back to chunked text. Message and document content is sent only to Telegram and is never
logged or written to SQLite by the output pipeline. A pending action is consumed before its chosen
prompt is enqueued/dispatched, so a crash in that narrow window can lose the action but never
duplicate execution; old inline keyboards remain visible until used or expired, but reuse is
rejected server-side by the one-time key and TTL.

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
| Replayed, wrong-user, or expired callback | Rejected silently or answered with a generic "no longer available" message; no prompt/run/store mutation (expired rows are never taken). |
| `/cancel` (`/stop`) | Requests OpenCode interrupt (`resume=false`), clears queued prompts on success, and marks the run `aborted` only after the interrupted event or reconciliation confirms it. |
| Crash after inbox write | Update is processed after restart if not yet dispatched; otherwise left for user decision. |
| Crash or timeout during prompt dispatch | Run is not retried automatically; user is asked. |
| SSE stream disconnect | Reconnect with backoff and jitter; reconcile run state through the API. |
| OpenCode server restart | Reconnect and reconcile; show real status, never invent completion. |
| Telegram 429 or network loss | Outbox retries with `retry_after`; responses may duplicate after an ambiguous timeout, actions never do. |
| Laptop sleep or long offline gap | Stale prompts are confirmed with the user; >24h gap is reported. |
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
