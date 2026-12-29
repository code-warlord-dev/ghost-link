# ADR-0003: Build a custom Rust daemon (D1)

- **Status:** Accepted
- **Date:** 2026-12-29
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#5](https://github.com/code-warlord-dev/ghost-link/issues/5),
  [ADR-0002](0002-toolchain-and-dependency-policy.md),
  [ADR-0004](0004-direct-opencode-api-backend.md),
  [ADR-0005](0005-telegram-long-polling-transport.md), [Architecture](../architecture.md),
  [Security model](../security.md)

## Context

The development plan made D1 (adopt/fork an existing Telegram bot or build from scratch) an open
decision: evaluate existing bots on a test repository first and adopt or fork one if it satisfies the
GhostLink invariants and scenarios. On 2026-12-29 the owner reviewed the candidates and the results
of a desk review with source inspection. No live pilot was run: the gaps below are architectural, and
no test bot was provisioned.

### Candidate overview

Snapshot of the public candidates reviewed on 2026-12-29:

| Candidate | Snapshot | Stack and OpenCode integration | Critical gaps against invariants |
| --- | --- | --- | --- |
| [grinev/opencode-telegram-bot](https://github.com/grinev/opencode-telegram-bot) | 1,412 stars, MIT, TypeScript, v0.32.1 (2026-12-27), active | OpenCode V2 via `@opencode/client` 2.0.16 and `@opencode-ai/sdk` 1.19.6, grammY, Node >= 22.14 | Most mature and feature-rich candidate, but: no `chat.type === private` filter; no TTL for permission confirmations; long commands and templates are truncated with an ellipsis while buttons remain; "Always" is sent without showing the rule first; spawns OpenCode as a child process inheriting the bot environment, including the Telegram token; systemd docs use one OS user; the bootstrap wizard writes `.env` with a token and password without an explicit `chmod 0600`; logs permission patterns; no durable inbox, outbox, or `update_id` tracking; `drop_pending_updates: true` and updates older than 60 s are dropped silently; projects are opened via `/open` from home directories. |
| [jaygupta17/opencode2-telegram](https://github.com/jaygupta17/opencode2-telegram) | 4 stars, MIT, TypeScript, v0.1.0 (2026-09-27) | `@opencode/plugin` 2.0.16, runs as an OpenCode plugin inside the agent process | Same OS user and process as the agent with token and options available there; an empty `allowFrom` default replies to anyone and reveals the chat ID; card text is truncated to 400 characters; pending permissions live in memory and are lost on reload; the offset is saved before processing; logs plugin options and writes `.tg-proof`. |
| [bani2016up/opencode-telegram-bot](https://github.com/bani2016up/opencode-telegram-bot) | 2 stars, MIT, TypeScript, pushed 2026-11-12, no release | OpenCode V1 only via `@opencode-ai/sdk` 1.18.25 | Best security patterns (SQLite action keys: random 16-byte ID, 600 s TTL, bound to the target user, one-time transactional consume; hashed Always patterns; SQLite directory `0700` and file `0600`), but V1-only; replies "Access is not approved" to strangers; truncates text to 3,500 characters while leaving buttons; no durable inbox, outbox, or `update_id` tracking; runs in memory. |
| [artickc/opencode-telegram-bot](https://github.com/artickc/opencode-telegram-bot) | 12 stars, MIT, TypeScript, v2.0.0 (2026-07-11) | `opencode acp` JSON-RPC over stdio, not the HTTP V2 API | An empty `ALLOWED_USERS` allows everyone; `OPENCODE_TRUST_ALL_TOOLS=true` auto-approves by default; auto-approves when sending the card fails; auto-retries up to 5 times and auto-resumes after a stream break by default; spawns ACP inheriting the full environment; no inbox or outbox. |

Excluded from consideration: [littlebearapps/untether](https://github.com/littlebearapps/untether)
(OpenCode 1.x only, explicitly rejects 2.x), [thefalconry/talon](https://github.com/thefalconry/talon)
(auto-approves permissions and tools, groups allowed by default, old SDK 1.x), and
[0xranx/golembot](https://github.com/0xranx/golembot) (no allowlist, groups allowed, spawns
`opencode run`, automatic `permission: allow`).

No candidate satisfies the invariants in [Security model](../security.md): allowlist by numeric
`from.id` with personal chats only, separate OS users, no automatic approval, one active run per
session, no automatic prompt replay, one-time TTL confirmations that show the full content, and
durable inbox/outbox state. Closing the gaps would mean rewriting security, storage, and transport
inside a foreign codebase.

Ideas worth borrowing without copying code:

- **grinev/opencode-telegram-bot:** V2 prompt/inbox flow, drafts and queue UX, recovery ideas.
- **bani2016up/opencode-telegram-bot:** one-time TTL SQLite callback actions, user binding, hashed
  Always rules, database permission checks.
- **jaygupta17/opencode2-telegram:** `sendMessageDraft` with `can_stop` and
  `stopped_message_generation` handling.

## Decision

1. **D1 accepted: build our own Rust daemon.** GhostLink is built in this repository as
   `ghost-linkd` in Rust per [ADR-0002](0002-toolchain-and-dependency-policy.md). We do not adopt or
   fork an existing bot. Existing bots are UX and design references only; no code is copied.
2. **Invariants come first.** The implementation enforces the complete
   [security invariants](../security.md) from the first commit: numeric `from.id` allowlist, personal
   chats only, separate OS users, no `--auto`, one active run per session, no automatic prompt replay,
   one-time TTL confirmation buttons that show the full content, and durable inbox/outbox state.
3. **Backend and transport follow D2 and D3.** The direct OpenCode V2 HTTP API is recorded in
   [ADR-0004](0004-direct-opencode-api-backend.md); outbound-only long polling is recorded in
   [ADR-0005](0005-telegram-long-polling-transport.md).
4. **Desk review, not a live pilot.** The decision rests on source inspection and the architectural
   gaps above. Gate G0 still requires a real permission event and sanitized fixtures from the
   Phase 0.2 API spike on OpenCode 2.7.0.
5. **Ideas, not code.** UX patterns listed above may inform our design, but any copied code would
   require license attribution and review; none is planned.

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Fork grinev/opencode-telegram-bot (most mature) | TypeScript, single OS user, environment leak to OpenCode, missing private-chat filter, no confirmation TTL, truncated confirmations, no durable inbox/outbox. Fixing these rewrites security, storage, and transport while inheriting upstream constraints. |
| Fork bani2016up/opencode-telegram-bot (best security patterns) | OpenCode V1-only SDK, in-memory runs, no durable inbox/outbox/`update_id`, truncated long content, replies to strangers. It would need a rewrite for the V2 HTTP API and durability. |
| Use jaygupta17/opencode2-telegram as a plugin | Runs inside the agent process as the same OS user, so the daemon/agent trust boundary (I3) is lost; fail-open empty allowlist, in-memory permissions, offset saved before processing. |
| Fork artickc/opencode-telegram-bot | Fail-open allowlist, default auto-approval, automatic retry and resume, full environment inheritance, and ACP instead of the chosen HTTP V2 API. |
| Adopt an excluded candidate | Untether rejects OpenCode 2.x; Talon and Golembot allow groups or auto-approve permissions and tools. |

## Consequences

### Positive

- One Rust codebase aligned with ADR-0002, ADR-0004, and ADR-0005; invariants are designed in rather
  than patched around.
- Full control over SQLite inbox/outbox, pending actions, recovery, and the Telegram transport.
- Mature UX ideas from the evaluated bots accelerate design without inheriting their architecture.

### Negative

- More implementation work: security, storage, transport, and UX from Phases 1–4 must be built and
  maintained in-house.
- No upstream feature stream or bug-fix feed; the project owns every bug and compatibility update.
- The decision was not validated by a live pilot, so Phase 0.2 may surface assumptions that need an
  ADR update.

### Follow-up

- Phase 0.2: run the API spike on OpenCode 2.7.0, observe a real permission event, and commit
  sanitized fixtures in `docs/spikes/` to close Gate G0.
- Phase 1.1: create the Cargo workspace and Rust CI; Phase 2.1: Telegram long-polling adapter;
  Phase 2.2: thin OpenCode HTTP/SSE adapter.
- If Phase 0.2 or later work contradicts this decision, supersede it with a new ADR.

## References

- [grinev/opencode-telegram-bot](https://github.com/grinev/opencode-telegram-bot)
- [jaygupta17/opencode2-telegram](https://github.com/jaygupta17/opencode2-telegram)
- [bani2016up/opencode-telegram-bot](https://github.com/bani2016up/opencode-telegram-bot)
- [artickc/opencode-telegram-bot](https://github.com/artickc/opencode-telegram-bot)
- [ADR-0002: Toolchain and dependency freshness policy (D4)](0002-toolchain-and-dependency-policy.md)
- [ADR-0004: Direct OpenCode V2 HTTP API backend (D2)](0004-direct-opencode-api-backend.md)
- [ADR-0005: Outbound-only Telegram long polling (D3)](0005-telegram-long-polling-transport.md)
- [Architecture](../architecture.md), [Security model](../security.md),
  [Roadmap](../roadmap.md)
- [Development plan](<../Telegram-пульт для локального AI-агента план разработки.md>)
