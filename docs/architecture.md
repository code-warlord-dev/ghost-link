# Architecture

> **Status:** target design, pre-alpha. No daemon code exists yet. Decisions still marked *open* in
> [the ADR index](adr/README.md) will be recorded before the affected components are implemented.
> The Russian [source planning notes](README.md#source-planning-notes-russian) remain available for
> context; this document and the ADRs prevail.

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

### Planned workspace layout

Working crate names; the exact split is finalized in Phase 1.1.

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
7. Progress is rendered to Telegram (streaming draft where available, otherwise edited or final
   messages). Large diffs and logs are sent as documents.
8. On completion the run moves to `Done`, `Failed`, or `Aborted`; the final answer is sent as a normal
   message and the chat returns to idle.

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

### 5.3 Cancellation

`/cancel` (with `/stop` as an alias) requests interruption of the active run through OpenCode's
interrupt endpoint. The run moves to `Aborted` only after the backend confirms or state
reconciliation proves it stopped.

### 5.4 Restart, sleep, and reconciliation

- On startup the daemon reconciles active runs and open confirmations with the OpenCode API before
  serving new work. The event stream is not assumed to replay missed events.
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

SQLite tables (schema details land with Phase 1.1/2.2):

| Table | Purpose |
| --- | --- |
| `chat_state` | `chat_id`, active `session_id`, selected project, selected model. |
| `inbox` | Unique `update_id`, payload reference, status (`received`, `dispatching`, `done`), timestamps. |
| `runs` | Session, run status, Telegram status message ID, timestamps, failure reason. |
| `pending_actions` | Short callback key, action type, backend request ID, expiry, consumed flag. |
| `outbox` | Outbound Telegram messages, retry state, next attempt time, idempotency metadata. |

The database lives in a service-user-only directory (`0700` directory, `0600` database file). No
message text is written to logs; storage of conversation content is limited to what is required to
reconcile active work and deliver outbound messages.

## 7. Transport and backend assumptions

These are the recommendations from the planning notes; D1–D3 are open ADRs until accepted, while the
language decision (D4) is accepted in [ADR-0002](adr/0002-toolchain-and-dependency-policy.md).

- **Backend:** talk directly to the local OpenCode server API rather than routing through Open WebUI.
  Open WebUI remains an option only if browser chat/history is required.
- **Transport:** long polling from the daemon. A webhook relay behind Cloudflare Tunnel is the
  documented alternative if instant "machine offline" replies at the edge become necessary.
- **Language:** Rust for the daemon, with `core` free of I/O — accepted in
  [ADR-0002](adr/0002-toolchain-and-dependency-policy.md) (latest stable Rust, edition 2024).
- **Adopt vs build:** evaluate existing Telegram–OpenCode bots first on a test repository before
  committing to a custom implementation.

If an existing bot satisfies the security invariants and scenarios, Phases 2–3 become modifications
or a fork. That decision is recorded before code is written.

## 8. Failure semantics summary

| Situation | Required behavior |
| --- | --- |
| Duplicate Telegram update | Ignored by unique `update_id`; no duplicate prompt. |
| Crash after inbox write | Update is processed after restart if not yet dispatched; otherwise left for user decision. |
| Crash or timeout during prompt dispatch | Run is not retried automatically; user is asked. |
| SSE stream disconnect | Reconnect with backoff and jitter; reconcile run state through the API. |
| OpenCode server restart | Reconnect and reconcile; show real status, never invent completion. |
| Telegram 429 or network loss | Outbox retries with `retry_after`; responses may duplicate after an ambiguous timeout, actions never do. |
| Laptop sleep or long offline gap | Stale prompts are confirmed with the user; >24h gap is reported. |
| Unauthorized user or group chat | Silent drop before parsing; no agent action. |

## 9. Open decisions

| ID | Decision | Recommendation in the plan | Status |
| --- | --- | --- | --- |
| D1 | Adopt/fork an existing bot or build from scratch | Evaluate existing bots first on a test repository | Open |
| D2 | Agent backend | OpenCode server API directly | Open |
| D3 | Telegram transport | Long polling, outbound only | Open |
| D4 | Implementation language | Rust | Accepted — [ADR-0002](adr/0002-toolchain-and-dependency-policy.md) (Rust, latest stable, edition 2024) |

Each accepted decision becomes the next numbered ADR. See [`docs/adr/README.md`](adr/README.md).
