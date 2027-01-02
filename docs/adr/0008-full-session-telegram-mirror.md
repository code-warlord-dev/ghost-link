# ADR-0008: Full session conversation mirror to Telegram

- **Status:** Accepted
- **Date:** 2027-01-02
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#136](https://github.com/code-warlord-dev/ghost-link/issues/136),
  [ADR-0007](0007-single-poller-and-bridge-absorption.md),
  [Architecture](../architecture.md), [Security model](../security.md),
  [Configuration](../configuration.md), [Runbook](../runbook.md)

## Context

ADR-0007 P1.5 added a bounded reverse TUI→Telegram mirror limited to new `type=user`
text/images in `bridge` mode only. The owner explicitly wants a complete two-way conversation
mirror instead: in an allowlisted private chat with a bound trusted OpenCode session, all
visible conversation messages should flow both ways. TUI/GUI-originated user text/images and
finalized assistant text must reach Telegram, while Telegram-originated prompts must reach the
same OpenCode session and keep delivering final answers through the durable outbox once.

The user-only restriction created gaps in normal use: TUI/GUI assistant replies were absent
from Telegram, and binding a session in the default `pult` mode left the mirror disabled. The
owner also requested an explicit source annotation in both directions and a consistent
Telegram-origin marker in both modes so echo suppression and auditability do not depend on the
selected chat mode.

Assistant mirroring introduces two new failure edges that the design must bound:

- **Partial assistant text.** OpenCode exposes a streaming/partial assistant message without a
  `finish` value before finalization; mirroring it could send incomplete text or advance the
  cursor before the final answer arrives.
- **Duplicate final answers.** Telegram-originated runs already deliver their final answer via
  the durable outbox. Mirroring the corresponding assistant message would duplicate it. A
  tool-heavy run can contain many assistant entries and fill a message page, so finding the
  nearest preceding user message for origin/dedupe must use bounded pagination rather than
  unbounded history reads.

## Decision

Extend the existing bounded mirror into a full-session conversation mirror while keeping the
single-poller, admission, confirmation, outbox, and privacy architecture unchanged.

### 1. Active in both modes when a session is bound

- Mirroring is active whenever the chat has a **bound trusted session**, in both `pult` and
  `bridge` modes. `MirrorState`/`/status`/`/help` show `Mirror: disabled` only when no session
  is bound.
- Paused semantics on an unavailable session (`Mirror: paused: session unavailable`, one
  static content-free notice per pause event, explicit resume only after successful `/resume`,
  `/new`, or `/mode`) are unchanged.
- `/mode` behavior differences remain: `pult` may auto-create a session for prompts; `bridge`
  requires a bound session and never auto-creates. Commands work in both modes.

### 2. Selection, cursors, and bootstrap

- Mirror selection includes `type=user` and `type=assistant` messages, sorted oldest→newest
  from the newest-first API result. Other types (`idle`, `system`, `synthetic`, `skill`,
  `shell`, `compaction`, switch markers) are ignored.
- Existing schema v10 `bridge_cursors` metadata (`last_message_id`/`last_created`/`updated_at`)
  is unchanged. No schema migration or new config field is added.
- Fresh bootstrap stores the newest mirrorable user/assistant message without forwarding
  history. Existing cursors resume safely; session changes reset/bootstrap as before.

### 3. Telegram-origin marker in both modes

- Every Telegram-originated prompt that reaches OpenCode carries the plain-text final line
  `└─ Отправлено из Telegram` appended exactly once in both `pult` and `bridge` modes (text,
  image/album, PDF, voice, and queued/stale-retried dispatch paths).
- The marker is transient in prompt/model context only: it is never persisted in SQLite
  inbox/`prompt_text`/pending/queued/outbox rows, logs, or `Debug`.

### 4. User and assistant mirroring

- **User messages** preserve existing bounded behavior: text and inline JPEG/PNG/WebP images
  (maximum 4 valid images, maximum 10 MiB decoded each, MIME plus magic validation, HTML
  escaping/chunking ≤4000 UTF-16) with the escaped italic signature
  `<i>└─ Отправлено с <instance_label>.OpenCode.TUI</i>` on the last chunk and caption rules
  unchanged.
- **Assistant messages** mirror only completed visible text via
  `SessionMessage::assistant_text()` (text content parts only; reasoning/tool parts ignored).
  - If `finish` is absent (streaming/partial), do not mirror and do not advance the cursor past
    it; stop this polling cycle and retry next poll so the finalized text is delivered once.
  - If `finish` is present and text is empty/whitespace/tool-only, skip with a static log reason
    and advance the cursor.
  - Finalized non-empty text is HTML-escaped and chunked to ≤4000 UTF-16 code units with the
    distinct escaped italic signature
    `<i>└─ Ответ из <instance_label>.OpenCode.TUI</i>` appended only to the last chunk.
  - Assistant messages never carry images; non-text assistant parts are ignored.

### 5. Origin dedupe with bounded pagination

- Each assistant message's origin is determined by its **nearest preceding user message** in
  the ordered session sequence:
  - Telegram-originated user message (`telegram_origin_skip_reason`: daemon prompt ID
    `msg_<32 lowercase hex>`, bridge marker, legacy prefix/ID) → skip the assistant message
    with a static log reason and advance the cursor. All assistant entries after that Telegram
    user prompt are skipped until the next user prompt, so the durable outbox final answer is
    delivered once and not duplicated.
  - TUI/GUI-originated user message (normal ID) → mirror the finalized assistant text. Tool
    steps with a `finish` value and non-empty visible text are mirrored once; empty/tool-only
    steps are skipped/advanced.
- Message retrieval uses OpenCode `GET /api/session/{id}/message` pagination (`limit` up to
  200, `order=desc|asc` on the first page only, optional `type=user|assistant`, opaque `cursor`)
  with a strict bound: at most **4 message pages** (200 per page) per chat polling cycle and at
  most **4 older origin-lookup pages** to resolve an assistant origin. Following a cursor omits
  `order` (OpenCode rejects cursor combined with order and infers order from the cursor) and
  keeps the same optional `type` filter as the first page (OpenCode documents that type must not
  change across a cursor chain). Origin lookup follows the same unfiltered cursor chain as the
  first message page and retains only `type=user` nodes from those older pages. No unbounded
  history fetch is allowed.
- If the nearest preceding user truly cannot be determined after the bounded lookup (for
  example an orphan assistant message or an origin beyond the page bound), fail safe by
  skipping the assistant message with a static log reason and advancing the cursor rather than
  risking a duplicate Telegram answer. If the lookup fails transiently, keep the cursor and
  back off.

### 6. Delivery, persistence, and privacy

- Mirror delivery remains direct best-effort `sendMessage`/`sendPhoto`, not the durable outbox.
  Final answers and notices for Telegram-originated runs continue through the durable outbox
  once.
- No mirror text, caption, bytes, base64, signature, or prompt marker enters SQLite
  inbox/outbox/pending/queued rows, logs, or `Debug`; only cursor metadata is stored. Logs
  carry static IDs/counts/reasons/error kinds/HTTP statuses only.
- Existing `[bridge]` bounds (`mirror_poll_ms` 750–5000, `max_concurrent_mirrors` 1–32,
  `instance_label` 1–32 safe ASCII) remain; no new config field is required.
- **No new security invariant is added: I1–I15 remain preserved.** Single-poller ownership,
  allowlist/private-chat admission, one active run per session, no automatic prompt replay,
  no `--auto`, model/voice settings, and systemd hardening are unchanged.

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Keep user-only/bridge-only mirror | Leaves TUI assistant replies invisible and silently disables mirroring in default `pult` mode; does not satisfy the owner's full-conversation request. |
| Mirror Telegram-originated assistant messages too and suppress outbox answers | Breaks the durable outbox final-answer guarantee and confirmation/notice semantics; suppressing outbox answers would also drop run notices or fail closed behavior. |
| Skip all assistant messages containing tool parts or multiple steps | Drops visible final text after tool-heavy runs; finalized text per assistant entry is safe once origin is known. |
| Unbounded page scan to find preceding user | Long tool chains could exceed API/host/memory bounds; bounded pagination with fail-safe skip avoids unbounded load and duplicate answers. |
| Deduplicate by text comparison or local run state only | Text can repeat and OpenCode sessions can be driven from the TUI; nearest-preceding-user origin from ordered session messages is deterministic and covers restarts. |

## Consequences

### Positive

- Bound allowlisted chats see a complete conversation mirror in both `pult` and `bridge`
  modes, with explicit user and assistant signatures and one consistent Telegram-origin marker.
- Duplicate final answers and partial-assistant sends are prevented by origin dedupe and
  finish-gating; bounded pagination caps API/memory work even on tool-heavy sessions.
- Cursor schema, config, single-poller behavior, outbox durability, and hardening are unchanged.

### Negative

- Mirror delivery remains best-effort direct: a crash or ambiguous send can duplicate or lose a
  mirror message.
- Bounded pagination can fail-safe skip an assistant message whose nearest preceding user lies
  beyond the bound; this is preferred over unbounded reads or duplicate Telegram answers.
- Tool-heavy sessions may incur up to the bounded page/lookup requests per poll cycle, with the
  existing per-chat backoff and concurrency cap.

## Deployment and follow-up

- Implementation is repository-side in Issue #136 with unit, loopback mock integration,
  contract, log/DB leak, marker, and signature tests.
- Host deployment is pending an owner local-admin window; no host/systemd/model/voice changes
  are part of this ADR.
- P1.8 final security gate remains pending and must include an expanded review of the
  full-session mirror (assistant mirroring, pult active semantics, origin/pagination bounds,
  marker/echo edges, and log/SQLite scans).

## References

- [Issue #136: full session conversation mirror to Telegram](https://github.com/code-warlord-dev/ghost-link/issues/136)
- [ADR-0007: Single-poller architecture and TUI bridge absorption](0007-single-poller-and-bridge-absorption.md)
- [Architecture](../architecture.md), [Security model](../security.md),
  [Configuration](../configuration.md), [Runbook](../runbook.md)
