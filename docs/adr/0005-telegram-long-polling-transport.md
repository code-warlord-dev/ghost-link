# ADR-0005: Outbound-only Telegram long polling (D3)

- **Status:** Accepted
- **Date:** 2026-12-29
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#5](https://github.com/code-warlord-dev/ghost-link/issues/5),
  [ADR-0002](0002-toolchain-and-dependency-policy.md),
  [ADR-0003](0003-build-custom-rust-daemon.md),
  [ADR-0004](0004-direct-opencode-api-backend.md), [Architecture](../architecture.md),
  [Security model](../security.md), [Roadmap](../roadmap.md#phase-5--external-heartbeat-optional)

## Context

D3 asked how Telegram updates reach the daemon: outbound-only long polling or a webhook relay behind
Cloudflare Tunnel and a Worker. The development plan recommended long polling. Facts verified on
2026-12-29:

- **Long polling is outbound HTTPS only.** The daemon calls `getUpdates`; there is no public
  endpoint, domain, tunnel, or Cloudflare Access. The laptop must still be online to work. Telegram
  retains undelivered updates for up to 24 hours. The optional Phase 5 heartbeat Worker provides
  offline alerts without opening any inbound port.
- **Telegram Bot API 10.5** (2026-11-22, [Bot API](https://core.telegram.org/bots/api)):
  - `sendMessageDraft` works in private chats only, is ephemeral for about 30 seconds, and the final
    message must be sent with `sendMessage`. It supports `can_stop` and `keep_on_stop`.
  - The update `stopped_message_generation` (`MessageGenerationStopped {chat, message_thread_id?,
    draft_id}`) has **no `from.id`**. Authorization must validate `chat.id` against the allowlist and
    require a private chat.
- **Rust Telegram crates.** `frankenstein` 0.54.0 (2026-11-28) supports
  `SendMessageDraftParams {can_stop, keep_on_stop}` and `Update::StoppedMessageGeneration`.
  `teloxide` 0.17.0 (2025-07-11) lacks these as of this review. `frankenstein` is a candidate for
  implementation; the final crate choice is made in Phase 1.1.
- **Webhook alternative.** A Cloudflare Worker plus Tunnel, Access, and a custom domain adds
  infrastructure and a public surface. Its only benefit is an instant "offline" reply at the edge,
  which the optional heartbeat Worker covers later without touching the message path.

## Decision

1. **D3 accepted: outbound-only long polling.** The Telegram transport is `getUpdates` over outbound
   HTTPS. No Cloudflare Tunnel, Worker, Access, or custom domain is part of the message path. The
   optional external heartbeat Worker remains a Phase 5 feature for offline alerts only.
2. **Polling lifecycle rules.**
   - Call `deleteWebhook` at startup; webhooks and long polling are mutually exclusive.
   - Run strictly one daemon instance per bot token; a second instance receives HTTP 409 and must
     fail loudly instead of competing for updates.
   - Record every accepted update in the SQLite `inbox` before acknowledging the offset. Never use a
     negative offset.
   - Request only the needed update types via `allowed_updates`: `message`, `callback_query`, and
     `stopped_message_generation`.
   - Ignore duplicate `update_id` values.
   - Updates whose `message.date` is older than the configured threshold require user confirmation
     instead of executing silently; offline gaps longer than 24 hours are reported after reconnect.
3. **Draft streaming and stop handling.** Use `sendMessageDraft` for in-progress output in private
   chats, always followed by a normal `sendMessage` for the final answer. Support `can_stop` and
   `keep_on_stop`, and handle `stopped_message_generation` by validating the allowlisted `chat.id` and
   private chat type, because the update carries no `from.id`. The Telegram adapter must support
   these Bot API 10.5 types; final crate selection is part of Phase 1.1.
4. **Webhook stays documented but not chosen.** Adopting a webhook relay requires a new ADR
   superseding this one.

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Cloudflare Worker webhook relay with Tunnel, Access, and a custom domain | Adds a public hostname, tunnel, Access configuration, Worker code, and a public webhook surface; the only benefit is an instant edge "offline" reply, later covered by the optional Phase 5 heartbeat Worker. |
| Self-hosted webhook endpoint | Requires a public inbound port or tunnel and TLS termination on the laptop, directly violating the outbound-only goal and expanding the attack surface. |
| Long polling plus webhook fallback | Two transports in the message path double the state and security review; the webhook path would also need the inbox write before HTTP 200. Not justified before Phase 5. |

## Consequences

### Positive

- No public endpoint, domain, tunnel, or Cloudflare Access; the laptop stays free of inbound ports.
- One transport path with a simple firewall and deployment story; optional offline alerts stay
  separate in the Phase 5 heartbeat Worker.
- Bot API 10.5 draft streaming and stop handling work over polling without extra infrastructure.

### Negative

- The laptop must be online to work; there is no edge reply while it is offline, and offline alerts
  wait for Phase 5.
- Telegram retains undelivered updates for up to 24 hours; longer gaps lose updates and must be
  reported to the owner.
- Long polling requires careful offset persistence, duplicate suppression, `deleteWebhook`, and
  single-instance enforcement.
- `stopped_message_generation` has no `from.id`, so its authorization relies on allowlisted
  `chat.id` plus private-chat validation.
- `sendMessageDraft` output is ephemeral (~30 s, private chats only), so a final `sendMessage` is
  always required and crate support for these Bot API 10.5 types must be verified.

### Follow-up

- Phase 1.1: choose the Rust Telegram crate (`frankenstein` 0.54.0 is the candidate) and confirm
  support for `sendMessageDraft` with `can_stop`/`keep_on_stop` and
  `Update::StoppedMessageGeneration`.
- Phase 2.1: implement the polling loop with `deleteWebhook`, `allowed_updates`, inbox-before-offset
  persistence, duplicate `update_id` suppression, and single-instance handling.
- Phase 2.4 and Phase 3.3: text splitting, `sendMessageDraft` streaming, and
  `stopped_message_generation` handling with `chat.id`/private-chat checks.
- Phase 4.3: stale-update confirmation and >24 hour gap reporting.
- Phase 5: optional Cloudflare Worker heartbeat for offline alerts, outside the message path.
- If webhooks become necessary, supersede this ADR with a new one.

## References

- [Telegram Bot API](https://core.telegram.org/bots/api)
- [`frankenstein` crate](https://crates.io/crates/frankenstein),
  [`teloxide` crate](https://crates.io/crates/teloxide)
- [ADR-0002: Toolchain and dependency freshness policy (D4)](0002-toolchain-and-dependency-policy.md)
- [ADR-0003: Build a custom Rust daemon (D1)](0003-build-custom-rust-daemon.md)
- [ADR-0004: Direct OpenCode V2 HTTP API backend (D2)](0004-direct-opencode-api-backend.md)
- [Architecture](../architecture.md), [Security model](../security.md),
  [Roadmap](../roadmap.md)
- [Development plan](<../Telegram-пульт для локального AI-агента план разработки.md>)
