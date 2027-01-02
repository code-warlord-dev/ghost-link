# Future product ideas backlog

> **Status: non-binding future backlog — not implemented, not accepted scope.**
> This document records the owner's future product ideas for evaluation after the ADR-0007
> single-poller plan is complete. Nothing here is implemented, approved, scheduled, or part of the
> current roadmap or accepted architecture. Each picked idea requires its own Issue and, where it
> affects architecture, persistence, callbacks, network exposure, or security, an ADR and security
> review before implementation. This document does not change current roadmap phases, gates, or
> commitments.

## Purpose and rules

The ideas below are grouped by rough value/risk and are **not ordered commitments**. The owner's
highest-priority post-bridge-absorption feature is the interactive command input UX described below
(Priority 0 / #1); the remaining recommended priority in
[Recommended owner priority after ADR-0007](#recommended-owner-priority-after-adr-0007) is a
suggestion for sequencing after the current single-poller cutover and security gate; it is not
approval to implement anything.

Every picked idea must:

- start with a separate Issue containing concrete scope, threat review, tests, and acceptance
  criteria; add an ADR when architecture, persistence, network surface, authorization, callbacks,
  or other security-relevant behavior changes;
- preserve invariants I1–I15 in [Security model](security.md) (I15 is established by ADR-0007 and
  arrives with P1.2), including the numeric `from.id` allowlist, private chats only, separate OS
  users, no `--auto`, one active run per session, no automatic prompt replay, and fail-closed
  one-time TTL confirmation buttons bound to the owner and chat;
- keep all new state metadata-only unless a separately accepted ADR explicitly approves more; never
  store raw message content, prompts, media bytes, transcripts, or secrets in SQLite or logs longer
  than the existing delivery rules require;
- route every confirmation, form answer, prompt, and privileged action through the existing
  fail-closed flows; never pre-approve, bypass, or auto-answer OpenCode permissions or forms;
- obtain explicit prior owner approval before any model or variant change, per
  [`AGENTS.md`](../AGENTS.md); presets, templates, buttons, workspaces, or defaults must never
  switch models or fall back silently;
- use only exact trusted project configuration keys/paths and safe validated identifiers; never
  accept user-supplied paths, expose filesystem paths, or log tokens, real user IDs, hostnames,
  message content, or raw command arguments;
- keep credentials, configuration, migrations, backups, cutover, rollback, and host/systemd
  operations local-admin-only, never reachable from Telegram, and never weaken OS users, systemd
  hardening, or the accepted `systemd-inhibit` honest-denial policy;
- respect bounded inputs, outputs, memory, rate limits (I15 after P1.2), and the durable outbox /
  dedupe rules; interactive action UI stays direct and fail-closed, and informational notices use
  the outbox where appropriate.

## Prerequisites and dependencies

Do not start these product features before the **ADR-0007 P1.1–P1.8 cutover and final security
gate** completes. The ideas intentionally reuse that work instead of creating parallel mechanisms:

| ADR-0007 step | Why future ideas depend on it |
| --- | --- |
| P0.3 | Stabilized SSE reconnects are needed before SSE health/liveness reporting is trustworthy. |
| P1.1 | Schema v10 migration, verified pre-migration backup, integrity/row/legacy-metadata checks, and rollback rules provide the base for any later metadata table or migration, including interactive callback payload and waiting-state storage. |
| P1.2 | `[rate_limits]` and invariant I15 protect new commands, status refreshes, buttons, and callbacks from floods; interactive selection callbacks count in the callback bucket and ForceReply answers count as messages. |
| P1.3 | Scoped `setMyCommands` lifecycle ensures only working commands are advertised to the owner; bare interactive commands are advertised only once their selector/ForceReply UX works. |
| P1.4 | Per-chat `pult`/`bridge` mode, `/mode`, unified daemon pipeline, and `/status`/`/help` fields provide mode and bridge context. |
| P1.5 | Session-aware reverse-mirror cursors and pause/unavailable state provide the mirror state reported by status and `/where`; ADR-0008 / Issue #136 expands this to full-session user/assistant mirroring in both pult and bridge modes with bounded origin dedupe (no schema change). |
| P1.6 | Chat-scoped session aliases, `/sessions` labels, `/resume` by alias or session ID, and switch markers via the durable outbox are the base for interactive `/resume`/`/alias` selection and for workspaces, pins, and recent history. |
| P1.7 | Cutover/fallback safeguards (executed on the target host 2027-01-02: `ghost-linkd` sole poller, owner bridge inactive+disabled, legacy port `49374` retired, P1.5/P1.6 pilot smoke completed; fallback safeguards/smoke recorded with legacy-target follow-up) remove the manual handoff window before health/idle semantics are defined. |
| P1.8 | Final I1–I15 security review, log/SQLite scans, and sanitized evidence remain pending and must include the expanded full-session mirror security review (assistant mirror, pult active semantics, origin/pagination, marker/echo edges; ADR-0008 / Issue #136), and are required before any new feature work, including new callback/waiting-state handlers. |

Additional reuse notes:

- Interactive command input UX must reuse the existing `pending_actions`/one-time TTL machinery
  (currently schema v10 with `busy_choice`, `permission_choice`,
  `permission_always_confirm`, `form_choice`, and `stale_message` actions), the strict 64-byte
  callback parser, and P1.2/I15, P1.3, and P1.6; never weaken existing permission/form/stale/busy
  callback semantics or add a second confirmation mechanism.
- Workspaces must reuse P1.6 aliases and existing project/session binding state; do not add a second
  alias system or session resolver. Workspaces, pinned sessions, `/recent`, and quick action
  buttons must also reuse the interactive selection/ForceReply mechanism and callback safety model
  from the highest-priority section rather than adding parallel callback or waiting-state systems.
- Rich `/status`, `/where`, and local status views must reuse P1.3/P1.4/P1.6 fields and existing
  `runtime_state` poll markers rather than duplicating state.
- Health degradation notifications must reuse the existing durable outbox and deterministic dedupe /
  incident-marker patterns; any notification path that cannot use a stuck outbox needs explicit
  design and security review.
- P2.1 (`ProtectHome=read-only` symlink verification) and P2.2 (`systemd-inhibit` policy) are separate
  operational follow-ups; backlog work must not weaken either.
- Multi-backend agent support (item 16) is future architecture beyond the current plan: it depends
  on the completed ADR-0007 P1.1–P1.8 cutover and security gate and on its own separately accepted
  "Multi-backend support" ADR before any implementation. It is not part of current P1.7/P1.8 or
  the Priority 0 interactive command input UX; its future ADR must account for adapter boundaries,
  backend-scoped aliases, and reverse-mirror reuse without breaking current OpenCode state.

## Highest priority after bridge absorption: interactive command input UX (Priority 0 / #1)

> **Status: Backlog / not implemented / not accepted scope.**
> This is the owner's highest-priority post-bridge-absorption feature: implement it as the first
> product feature immediately after the ADR-0007 P1.1–P1.8 bridge absorption/cutover, before
> workspaces, rich `/status`/`/where`, pinned sessions, `/recent`, or quick action buttons. It
> requires its own Issue, ADR, and security review before implementation.

### Problem

Telegram's command menu (`setMyCommands`) can send only bare commands; it cannot send command
arguments. After picking a command from the menu, the owner must type arguments manually, which is
slow and error-prone on mobile and makes bare `/project`, `/resume`, `/model`, `/variant`,
`/alias`, `/ws`, `/pins`, and `/recent` awkward or unusable. GhostLink needs an interactive
argument-input UX for both finite choices and free-form values while keeping every existing
explicit-argument command working.

**Current baseline (for accuracy):** `/project`, `/resume`, `/model`, and `/variant` exist today
and require exactly one validated argument; bare forms currently return static usage replies.
The session mirror baseline is full-session per ADR-0008 / Issue #136 (finalized user and
assistant messages in both `pult` and `bridge` modes when a session is bound; not user-only).
`/alias` arrives with ADR-0007 P1.6; `/ws`, `/pins`, and `/recent` belong to backlog items 1, 3,
and 9. Existing `pending_actions` (currently schema v10) already backs one-time TTL callbacks for
busy choice, permissions, forms, and stale-message confirmation with `chat_id`/`from.id` binding,
atomic consumption, and a strict 64-byte `callback_data` parser (`q`, `x`, `po`, `pa`, `pd`,
`ya`, `yn`, `fo`, `fc`, `sa`, `sd`). This design extends those patterns without weakening existing
parsers, unique indexes, or flows.

### Hybrid interaction model

Use inline keyboards backed by one-time TTL `pending_actions` for finite known option lists, and
Telegram `ForceReply` with a short-lived waiting state for free-form input.

#### Finite option lists: inline keyboards + one-time TTL `pending_actions`

- Create one `pending_actions` entry per selector with TTL **5–10 minutes**, bound to `chat_id`
  and `from.id`, fail-closed, and consumed at most once (`consumed_at` / used state). Consuming
  the row is atomic and happens before any state mutation or backend call.
- `callback_data` format is `gl:<type>:<token>`: `type` is a short action kind such as `proj`,
  `res`, `mdl`, `ws`, `pins`, `recent`, `cancel`, and `token` is a cryptographically random
  **8–12** character string in `[a-z0-9]`; total length is at most **64 bytes**. Never put raw
  session IDs, paths, model IDs, project names, or other long names in `callback_data`.
- Store the full validated action server-side in safe payload JSON (for example a nullable
  `payload_json` column on `pending_actions` or an equivalent dedicated table): the action plus
  validated `project_name`, `session_id`, `model`/`variant`, page cursor if needed, or `cancel`.
  Payload JSON holds only validated identifiers from trusted configuration/enabled catalogs and
  never raw unvalidated user strings, prompts, message content, media, paths, or secrets.
- Reuse `pending_actions` safely or add a dedicated metadata table/column only under a new
  migration with verified backup, integrity/row checks, rollback, ADR, and security review.
  Existing pending-action key rules (16–32 lowercase hex) and existing action parsers must stay
  strict for existing kinds; `gl:<type>:<token>` is a separately validated extension that keeps
  the 64-byte limit and all existing `CallbackAction` safety.
- Answer stale, expired, replayed, double-clicked, wrong-user, wrong-chat, or group callbacks with
  an "unavailable" answer and execute nothing. Include a **Cancel** button on every keyboard
  (`gl:cancel:<token>` or equivalent one-time token) that clears the pending action, waiting
  state, and keyboard with no side effects.
- Logs contain only static kind/token/result metadata (an opaque action reference where needed,
  never a reusable secret), never payload JSON, raw user input, message content, paths, or
  model/session details; follow existing redaction rules.

#### Free-form input: ForceReply + waiting state

- For free-form arguments (manual session ID/alias entry, alias name/target, manual
  `provider/model#variant`, and similar), send `ForceReply` with `selective: true` and a concise
  static `input_field_placeholder`, and persist a waiting state with TTL **2–3 minutes** in a
  dedicated table or bounded chat state: `waiting_kind`, `waiting_token`, `waiting_expires`, and a
  small safe `waiting_meta_json`.
- Waiting kinds include at least `resume_manual`, `alias_name`, `alias_target`, and
  `model_manual`; future free-form kinds use the same bounded state shape.
- The next allowlisted owner private message is treated as the command argument only when the
  waiting state is active, unexpired, and matches the expected chat/user/kind context (and reply
  linkage when Telegram provides it); otherwise it is handled as a normal prompt or command.
  Expired or mismatched text is never reinterpreted as a session ID, alias, model, or other
  argument.
- Always clear the waiting state on success, failure, cancellation, or expiry, including backend
  validation failures and command errors. While waiting, ordinary prompts are not mixed with the
  pending argument: they are queued or receive a polite static hint mentioning `/cancel` (no
  prompt-plus-argument mixing). `/cancel` and Cancel clear the waiting state and keyboard; media
  or unrelated messages never get stored as the argument.

#### Per-command hybrid behavior

Existing explicit-argument commands (`/project <name>`, `/resume <session-id or alias>`,
`/model <provider/model[#variant]>`, `/variant <name>`, `/alias ...`, `/ws ...`) keep working
unchanged; only the missing-argument path becomes interactive. `/alias`, `/ws`, `/pins`, and
`/recent` arrive with their own feature work and must reuse this mechanism when they do.

| Command | Bare command (no argument) | Explicit argument |
| --- | --- | --- |
| `/project` | Inline keyboard listing trusted projects from `[projects]` config plus Cancel; clicking switches project and clears the bound session | `/project <name>` switches directly, as today |
| `/resume` | Inline keyboard of 5–8 recent sessions for the current trusted project plus **Manual entry**; Manual entry opens ForceReply for a session ID or alias (waiting kind `resume_manual`) plus Cancel | `/resume <session-id or alias>` resolves and validates directly |
| `/model` | Inline keyboard of enabled chat models for the current trusted project catalog, up to 30, with **Prev**/**Next** pagination when long plus Cancel; clicking is an explicit owner model selection | `/model <provider/model[#variant]>` changes the model as today |
| `/variant` | Inline keyboard of advertised variants for the current model (including `default` reset), paginated if long, plus Cancel; clicking is an explicit owner variant selection | `/variant <name>` changes the variant as today |
| `/alias` | ForceReply for the alias name (`alias_name`) for the current bound session; if no session is bound or another target is chosen, a follow-up ForceReply (`alias_target`) for the validated target session ID | `/alias <name>` and `/alias <name> <session-id>` keep working per P1.6 |
| `/ws` | Inline keyboard listing the chat's workspaces plus Cancel (when the workspaces feature lands); clicking applies the validated workspace | `/ws <name>` / `/ws list` as defined by the workspaces feature |
| `/pins` / `/recent` | Inline keyboards of bounded pinned sessions (3–5) or recent contexts (5–7) plus Cancel (when those features land); clicking validates the target like `/resume` before switching | Existing direct `/pin`, `/unpin`, `/resume`, and related arguments remain unchanged |

### `/project` flow example

1. Owner sends bare `/project`.
2. GhostLink replies with an inline keyboard listing trusted projects from the `[projects]`
   config (callback data `gl:proj:<token>`) and a **Cancel** button (`gl:cancel:<token>`). No
   project name or path is placed in `callback_data`.
3. The owner taps a project. Admission (allowlist, private chat, I15), atomic one-time TTL
   consumption bound to `chat_id`/`from.id`, and server-side payload validation against the
   trusted project config must all succeed. Wrong-user, expired, replayed, or group callbacks
   answer unavailable and execute nothing.
4. On success GhostLink switches the chat to the trusted project, clears the bound session,
   sends the P1.6 switch marker through the durable outbox, and replies. The exact user-visible
   marker is `─── переключено на <project> / none ───` and the exact reply is
   ``Проект `<name>` выбран. Теперь `/sessions` или `/new`.``
5. Direct `/project <name>` performs the same switch, marker, and reply without a keyboard.

### Minimum first command set and sequencing

- Implement this interactive command-input UX as the **first product feature** immediately after
  the ADR-0007 bridge absorption/cutover, before the workspaces, rich status, pins, and recent
  features.
- Minimum first command set: `/project`, `/resume`, `/model` + `/variant`, `/ws`, `/alias`,
  `/pins`/`/recent`. The shared selection/ForceReply mechanism is built once; commands that exist
  after bridge absorption (`/project`, `/resume`, `/model`, `/variant`, and `/alias` with P1.6)
  integrate it immediately, and `/ws`, `/pins`, and `/recent` must use the same mechanism in
  their feature Issues rather than introducing parallel selectors or waiting-state systems.
- Keep the existing explicit-argument commands (`/project <name>`, `/resume <session-id or
  alias>`, `/model ...`, `/variant ...`, `/alias ...`, `/ws ...`) working exactly as specified;
  do not remove or break scripted/direct usage.
- P1.3 `setMyCommands` advertises a bare command only once its interactive path works; update
  `/help`, `/status`, and the relevant docs when bare commands become available.

### Security, privacy, and UX rules

- **Fail-closed admission and binding:** every selection callback and ForceReply reply passes the
  existing numeric `from.id` allowlist and private-chat admission first. Callback actions and
  waiting states are bound to `from.id` and `chat_id`, one-time, TTL-bounded, and fail closed;
  expired, replayed, double-clicked, wrong-user, wrong-chat, or group callbacks never execute and
  answer unavailable. Stale keyboards are removed best-effort; Cancel is always present.
- **Safe tokens and payloads:** crypto-random 8–12 character `[a-z0-9]` tokens, strict
  `gl:<type>:<token>` parser, `callback_data` at most 64 bytes, no raw session IDs/paths/long
  names in callback data, and only validated safe payload JSON stored server-side. No raw
  unvalidated user strings in payload or waiting metadata.
- **Trusted validation:** use exact trusted `[projects]` config keys and exact
  `location.directory` validation against the trusted project for session, resume, and
  model/variant actions (via the P1.6 alias/session resolver and existing session checks). Never
  accept user-supplied paths or expose filesystem paths, titles, or content in replies; use safe
  bounded labels only.
- **Explicit model/variant changes:** per [`AGENTS.md`](../AGENTS.md), model and variant changes
  require an explicit owner action/selection and are never silent, automatic, defaulted, or
  fallback-driven. Browsing, pagination, cancel, expiry, or failure never mutates the selected
  model/variant; all existing active-run, current-session, trusted-project, and exact
  enabled-catalog checks remain required.
- **Active-run and flow semantics preserved:** `/project`, `/new`, `/resume`, `/model`, and
  `/variant` keep their active-run blocking, one active run per session, no automatic prompt
  replay, no silent session creation, and no bypass of OpenCode permission/form flows. Callback
  execution failures are static and never retried automatically.
- **Rate limits and bounds:** I15 applies to all new selection callbacks (callback bucket) and
  ForceReply messages (message bucket), with `/cancel` in the existing independent emergency
  bucket; over-limit warnings stay static. Lists, pages, variants, payloads, and waiting metadata
  are bounded; pagination Prev/Next is bounded and side-effect-free. `callback_data` stays within
  64 bytes and malformed/oversized data is rejected.
- **Logs and storage:** logs carry only static kind/token/result metadata, never payload JSON,
  raw user input, message content, prompts, paths, or secrets. No raw content, media, or
  transcripts are persisted beyond existing delivery rules. Any new table/column needs a new
  post-v10 migration under P1.1 backup/integrity/rollback rules, an ADR, and security review.
- **Privacy and UX:** no paths or content in replies, HTML-escape rendered values, keep replies
  static and bounded, and ensure expired/replayed/wrong-user/group callbacks never execute or
  mutate state.

## Recommended owner priority after ADR-0007

Suggested order only, after P1.1–P1.8 complete; each step still needs its own Issue and reviews:

- **Priority 0 / #1 — Interactive command input UX** — first product feature immediately after
  bridge absorption/cutover, before existing priorities 1–5. Inline keyboards backed by one-time
  TTL `pending_actions` plus ForceReply waiting state for bare `/project`, `/resume`, `/model` +
  `/variant`, `/ws`, `/alias`, and `/pins`/`/recent`; see the section above. Depends on P1.1–P1.8
  (especially P1.2/I15, P1.3 menu, P1.6 aliases/markers) and existing `pending_actions`/TTL; needs
  its own ADR/security review for callbacks, waiting state, and any schema addition.
- **Existing priority 1 — Workspaces (`/ws`)** — high return, reuses P1.6 aliases/session state and
  switch markers; must reuse the interactive selection/ForceReply UX from Priority 0 for bare
  `/ws`.
- **Existing priority 2 — Rich `/status` + `/where`** — read-only visibility first; reuses
  P1.3–P1.6 fields and existing polling/runtime metadata.
- **Existing priority 3 — Pinned sessions + `/recent`** — fast switching; reuses P1.6 aliases,
  workspace selection validation, bounded metadata, and the interactive selection UX from
  Priority 0 for `/pins` and `/recent`.
- **Existing priority 4 — System health degradation notifications** — reliability with quiet,
  deduplicated notices; reuses outbox/dedupe and poller/SSE/outbox state.
- **Existing priority 5 — Quick action buttons after agent answer** — convenience with the largest
  callback and UX security surface; requires new ADR/security review, bounded one-time/TTL
  actions, and reuse of the same safe callback/pending-action model from Priority 0.

## High priority (high return, relatively low risk)

### 1. Workspaces / context presets

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Named, owner-defined context presets such as `work`, `side`, `research`, and
  `debug`. Each preset binds a trusted project, a session (or alias), and optionally a
  model/variant reference. Commands: `/ws work`, `/ws side`, and `/ws list` (create/edit/delete
  command details TBD in the Issue). Selecting a workspace updates the chat's bound project/session
  state and emits the normal P1.6 switch marker through the durable outbox; it does not create a
  session or send a prompt. Bare `/ws` uses the Priority 0 interactive selection keyboard instead
  of adding a separate selector UX.
- **Security and privacy:** Allowlisted private chat only; preset names and stored values are
  bounded metadata (trusted project key, safe session ID/alias, optional validated model/variant
  reference). Resolve aliases/sessions through the existing P1.6 resolver with exact
  `location.directory` validation against the trusted project and existing active-run blocking;
  stale/deleted sessions fail closed with a static reply and never auto-switch. No filesystem paths,
  titles, or content in replies/logs. **Any model/variant mutation still requires explicit prior
  owner approval per AGENTS.md**; a workspace cannot silently switch models, apply fallbacks, or
  bypass the validated location-scoped catalog flow. If a preset includes a model/variant, applying
  it must be an explicit owner-approved action, not an automatic side effect.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.6 schema/alias commands, session validation, and switch
  markers; existing trusted project/session/model context and active-run checks; Priority 0
  interactive selection/ForceReply UX for bare `/ws` and create/edit flows. New Issue, schema
  review if persisted, and ADR/security review for preset storage and model/variant semantics.

### 2. Richer `/status` + quick actions

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Extend `/status` with: per-chat mode (`pult` or `bridge`); current trusted
  project, session alias or short safe ID; mirror state; active run and queued-prompt count; recent
  safe error categories (no secrets or content); poller uptime and last successful poll time.
  Inline buttons under the status message could offer quick actions such as **Cancel run**,
  **Switch to last**, and **Go to work workspace**.
- **Security and privacy:** Read-only rendering must reuse P1.3/P1.4/P1.6 fields and existing
  `runtime_state` metadata; recent errors are static categories/status/error kinds only, never raw
  logs, messages, prompts, paths, tokens, or tool payloads. Every inline button is bounded
  callback data, one-time, bound to `from.id` and the private chat, and expires by TTL; expired,
  replayed, wrong-user, or group callbacks execute nothing. Buttons must not bypass OpenCode
  permission/form flows, TTL confirmations, rate limits (I15), or active-run rules. **Cancel run**
  uses existing `/cancel`/stop semantics with no automatic retry or double interrupt; **Switch to
  last** only appears when switch-history metadata exists and must validate the target like
  `/resume`; **Go to work workspace** only appears when workspaces exist and follows item 1's
  switch validation and marker.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.3 command menu, P1.4 mode/status fields, P1.5 mirror
  state, P1.6 aliases/session state; Phase 4.3a `last_poll_at` metadata; item 1 for workspace
  button; item 9 for last-context history. New Issue and ADR/security review for callback actions
  and any new status aggregation.

### 3. Pinned sessions

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Pin a small bounded set of 3–5 important sessions per chat. `/pins` lists them
  with short aliases and allows fast switching without showing the full `/sessions` list.
  Likely commands are `/pin <alias|session-id>`, `/unpin <alias|session-id>`, and `/pins`; exact
  command names and selection UX are TBD in the Issue, but bare `/pins` reuses the Priority 0
  inline selection keyboard and validates every click like `/resume`.
- **Security and privacy:** Metadata-only bounded storage (trusted project key, safe session ID,
  short alias/label; no paths, titles, content, or history). Validate the session ID as a safe
  segment and fetch/verify the exact trusted `location.directory` before pinning and before every
  switch; fail closed on mismatch/missing/deleted sessions. Reuse P1.6 alias/session resolution and
  switch markers; switching obeys active-run blocking and never creates a session or replays a
  prompt. Stale pins show a static unavailable state and are not automatically repaired or
  switched.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.6 aliases, `/sessions`, `/resume` validation and switch
  markers; Priority 0 interactive selection/ForceReply UX for bare `/pins`; schema v10 migration
  foundation for bounded metadata or alias reuse. New Issue and ADR/security review if new
  persistence or aliases are added.

### 4. System health degradation notifications

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Quiet, content-free single-owner notices when a real degradation is detected,
  for example: the poller receives no updates or makes no successful poll-loop progress for more
  than a configurable N minutes; the OpenCode SSE stream stays disconnected beyond a grace
  period; or the outbox is stuck with overdue pending/sending work. Send one recovery notice
  after the component recovers; no repeated spam. Normal idle (including empty successful
  long-poll responses), expected manual/maintenance
  windows, and normal Telegram backoff must be distinguished from actual degradation.
- **Security and privacy:** Static content-free messages only: component and state/duration
  category, no prompts, message text, tokens, paths, user IDs, hostnames, or raw error details; logs
  carry static identifiers/counts/statuses only. Incident/dedupe state is bounded metadata only
  (for example component state, timestamps, dedupe key) with deterministic per-incident keys so
  restarts and repeated checks cannot spam. Reuse the durable outbox and dedupe patterns, with a
  separately reviewed bounded fallback design if the outbox itself is stuck. Allowlisted private
  chat recipients only; no new external service and no Cloudflare Workers in the message path
  (optional Phase 5 heartbeat remains separate and not implemented).
- **Dependencies:** ADR-0007 P0.3 (SSE stabilization), P1.1–P1.8; P1.4/P1.5 mode/mirror state;
  existing Phase 4.2 outbox/dedupe, Phase 4.3a polling markers, Phase 4.4 shutdown/crash markers.
  New Issue, ADR/security review for incident schema/thresholds and any non-outbox send path.

### 5. `/context` / `/where`

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Short read-only answer to "where/who am I talking to?", for example
  `You are writing to project-x / backend-refactor (bridge), mirror active.` Shows mode, trusted
  project, session alias or short safe ID (or `none`), and mirror state so the owner never has to
  guess. `/context` and `/where` are aliases; both work in `pult` and `bridge` modes.
- **Security and privacy:** Read-only and metadata-only; no paths, titles, message content,
  tokens, or secrets. Reuse the existing status/session/mirror lookup and safe labels; HTML-escape
  all rendered values and keep output bounded. No callbacks, no state mutation, no session lookup
  that could create a session; backend failures yield a static safe answer. Allowlisted private
  chat only; logs remain static.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.3 command menu registration, P1.4 mode/status fields,
  P1.5 mirror state, P1.6 alias/session labels. New Issue and lightweight security review for the
  displayed fields; no new persistence expected.

## Medium priority

### 6. Telegram quick action buttons after agent answer

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** After an agent answer, show a small bounded set of inline quick actions such
  as **Continue**, **Make summary**, **Show diff**, and **Run tests**, only where safe and allowed.
  Clicking an action runs the corresponding fixed, owner-visible prompt/action through the normal
  daemon prompt pipeline, including busy/queue handling and OpenCode permissions. This is **not** a
  universal remote shell.
- **Security and privacy:** Actions must route through the normal prompt/permission/security flow;
  no pre-approval, no automatic permission answers, no shell command construction from agent
  output, and no bypass of OpenCode `ask`/`deny` rules. **Run tests** (and any action that needs
  shell access) still requires the normal permission confirmation; **Show diff** must not become an
  arbitrary git/shell escape. Buttons: bounded count, random one-time callback keys within 64
  bytes, TTL, bound to `from.id`/chat/run/session, expired or superseded answers reject without
  action. Callback payloads contain no prompt/answer content; no pre-approval; no auto-replay after
  failure. Do not add a new content store to render buttons; use metadata and existing final-answer
  delivery paths. Reuse the Priority 0 callback/pending-action safety model (bounded one-time
  tokens, safe server-side payloads, one-time TTL binding) instead of a separate action scheme.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.2 rate limits/I15 callback bucket; existing Phase 4.2
  outbox final-answer delivery if buttons attach to outbox messages; existing prompt/queue/
  permission flows. New Issue and ADR/security review for attaching action keyboards to final
  answers and callback state.

### 7. Light digest

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** A light daily digest and/or on-demand `/digest` with aggregate activity:
  active sessions, prompt counts, permissions/interrupt counts, and top error categories without
  content. Delivery uses the durable outbox with dedupe; the schedule is opt-in and can be disabled.
- **Security and privacy:** Aggregates only; no message text, prompts, titles, tool output,
  transcripts, paths, secrets, or raw error strings. Top error categories are static bounded
  categories/codes. Compute from existing metadata where practical or add only bounded aggregate
  counters; no per-message content analytics and no external analytics/network service. Scheduled
  digest dedupe keys prevent duplicates across restarts/crashes; allowlisted private chats only;
  logs static counters/status only. Schedule changes require explicit owner action/config, not
  automatic enrollment.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.4 mode/session metadata; existing Phase 4.2 outbox/
  dedupe and runtime metadata; P1.2 rate limits. New Issue and ADR/security review for any new
  aggregate storage, scheduling, or schema change.

### 8. Media improvements

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** After voice messages are separately live-verified and explicitly opted in:
  allow voice answers to permission/form prompts via transcription, and mark voice interactions as
  important so they are not lost in history. For images, offer preset prompts such as
  **analyze as architecture diagram** and **find problems**. Reuse the existing bounded media
  pipeline and metadata-only storage.
- **Security and privacy:** Voice remains **disabled** until the existing gate passes: explicit
  `[voice] transcription_model` configuration (an approved audio-capable model, never switched
  silently), successful synthetic Ogg/Opus live verification, and owner opt-in. Transcription stays
  bounded, single-attempt, transient, and never stored in SQLite/logs; no local STT engine. Voice
  must never bypass fail-closed one-time TTL buttons, full-content/document-before-buttons, or
  owner/chat binding: answering a form/permission via voice requires a separately accepted
  ADR/security design that preserves I7/I14, and voice must not silently approve privileged
  actions. "Important" marking/history UX must be metadata-only and must not retain audio or
  transcripts beyond existing delivery rules. Image preset prompts are fixed static strings,
  bounded, cannot execute slash commands or shell, and preserve existing MIME/magic/10 MiB/30 MiB
  limits, transient data URLs, metadata-only storage, and logs redaction; no new model changes
  without explicit owner approval.
- **Dependencies:** ADR-0006 media pipeline and invariants I13/I14; ADR-0007 P1.1–P1.8 (and P1.4
  bridge media parity if applicable); explicit voice live gate; existing permission/form flows.
  New Issue and ADR/security review for voice-to-form/permission, importance markers, and image
  preset UX.

### 9. Switch history

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Remember the last 5–7 work contexts (bounded per chat) and expose `/recent`
  for quick selection and switching. Bare `/recent` reuses the Priority 0 inline selection
  keyboard and validates every click like `/resume`. A context is a trusted project plus
  session/alias (and any documented mode component if approved); switching emits the normal P1.6
  switch marker.
- **Security and privacy:** Bounded metadata-only history (trusted project key, safe session
  ID/alias; no paths, titles, content, or transcripts). Newest-first dedupe, bounded length, and
  no unbounded growth. `/recent` only lists safe labels and switches through the existing
  `/resume` validation (exact trusted `location.directory`, active-run blocking, fail-closed
  active checks); stale/deleted entries fail with a static reply and never auto-switch or replay
  prompts. If selectable via callbacks, obey one-time/TTL/from.id/private-chat rules and rate
  limits. Logs static only.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.6 aliases/session state and switch markers; Priority 0
  interactive selection UX for bare `/recent`; P1.4 if mode is included; schema v10 foundation for
  bounded persistence. New Issue and ADR/security review for history persistence (or reuse of
  metadata-only runtime state).

### 10. Read-only/maintenance mode

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** `/maintenance on` puts the chat in maintenance mode: accept only management
  commands and status (for example `/status`, `/help`, `/where`, `/maintenance off`), reject new
  prompts with a clear static message, and do not manipulate active runs or replay anything.
  Useful while repairing a project or session. `/maintenance off` is required to leave the mode.
  Whether the flag is persistent per chat or transient across restarts is TBD in the design.
- **Security and privacy:** Allowlisted private chat only; per-chat scope, never a host/systemd
  maintenance control and never credential operations. Reject prompts, media, workspace/pin/model/
  switch/export actions and new queues while on; no active-run cancellation/interrupt/manipulation
  and no automatic prompt replay. Existing runs may finish under normal rules; existing
  permissions/forms must not be auto-approved/answered and remain subject to TTL expiry and
  reconciliation. Persistence, if chosen, is metadata-only and must fail closed across restart
  until explicit `/maintenance off`; no auto-default-on. Rate-limit commands (I15), log static
  status only, and do not weaken any invariant.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.3 command menu lifecycle, P1.4 per-chat settings/mode
  infrastructure; P1.2 rate limits; existing active-run/permission/form/TTL/outbox semantics. New
  Issue and ADR/security review for mode persistence and interaction with active runs and
  confirmations.

## More powerful / with caveats

### 11. Local read-only status page on `127.0.0.1`

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** A local read-only status page bound only to `127.0.0.1` showing current chat
  state, mode, bound session/alias, queue, and health. No mutation, no action buttons with side
  effects, no public exposure. Optional access via an owner-managed SSH tunnel/Tailscale setup may
  be considered, but is not part of the base idea.
- **Security and privacy:** Strict loopback-binding only (`127.0.0.1`, never `0.0.0.0`/LAN),
  read-only GET/static rendering with no write endpoints; no secrets, tokens, paths, message
  content, prompts, raw logs, or hostnames. Safe labels/short IDs only; HTML-escape output and
  keep data bounded. No new authentication surface, remote exposure, reverse proxy, or Tailscale
  integration without an explicit ADR/security review and threat model. Do not weaken OS/systemd
  isolation; the page must not expose a route to host/credential operations or model changes.
- **Dependencies:** ADR-0007 P1.1–P1.8; existing health-check tooling and P1.3–P1.6 status
  fields; new Issue and mandatory ADR/security review because this adds a network endpoint.

### 12. Git status integration `/git`

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** `/git` returns short read-only information for the current trusted project:
  branch, dirty/clean state, and last commit summary. Bounded output, exact trusted project scope.
  Implement via a safe read-only call or fixed read-only OpenCode query—not a general git prompt.
- **Security and privacy:** No git write commands (no add/commit/push/fetch/checkout/reset/etc.),
  no user-supplied paths/arguments/refs/options, no shell interpolation, and no hooks/aliases.
  Exact configured trusted project directory only; fail closed if unset/invalid. Never expose or
  log paths, diffs, file contents, raw command output, tokens, or secrets; branch/commit display is
  bounded/sanitized and logs carry static status only. If routed through OpenCode, it must use the
  normal permission flow and cannot pretend to be read-only beyond the fixed query; prefer a
  separately reviewed fixed-argv read-only helper with timeout/output caps and cleared environment.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.4/P1.6 trusted project binding; P1.2 rate limits;
  existing OS isolation and OpenCode permission baseline. New Issue and ADR/security review for any
  daemon-side git subprocess or OpenCode read path.

### 13. Prompt templates

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Named owner-only prompt templates such as `/t review`, `/t explain`, and
  `/t security`; a template adds fixed instructions to the owner's supplied text and sends the
  result as a normal prompt. Stored owner-only; no shared or remote template library.
- **Security and privacy:** Allowlisted private chat with the owner only; template names/allowlist are
  validated and bounded. Template expansion happens after slash-command parsing; owner text and
  template content are prompt text, never re-parsed as slash commands or shell. Avoid persisting
  raw prompt/template content unnecessarily beyond existing delivery rules; prove no extra copies
  in SQLite/logs, and redact `Debug`. Templates cannot switch models, pre-approve permissions, or
  embed privileged actions; normal prompt, busy/queue, stale-confirmation, and permission flows
  still apply. If storage is needed, use a bounded owner-only local config/file store or
  separately reviewed metadata design—no shared library, import, or sync. Errors never echo raw
  template text; logs static/provenance-only (for example a bounded template name) without
  content.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.2 rate limits; existing command parser and prompt
  pipeline; schema v10 foundation if persisted. New Issue and ADR/security review for template
  storage/provenance/commands safety.

### 14. Multiple owner Telegram accounts

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** Enable a second explicitly allowlisted owner Telegram account (configured
  locally, for example adding a second entry to `allowed_user_ids` with defined multi-owner
  semantics). Still private chats, allowlist only, no groups.
- **Security and privacy:** Requires an explicit ADR and security review before any code. Define
  identity, confirmation, session/chat ownership, and authorization boundaries: confirmations and
  forms remain bound to the `from.id`/chat that was shown the content; never let one account
  approve what another was shown, share pending actions, or cross chat/session state without an
  explicit model. Decide whether sessions/workspaces/pins/history are per-chat or shared and
  enforce it fail-closed; no implicit shared control of an active session. Notifications/crash/gap
  recipients and rate limits need per-account/chat semantics; no self-service allowlist changes
  via Telegram, no group/channel support, and no weakening of I1/I2/I15. No model switching without
  explicit owner approval per AGENTS.md—define which owner(s) may approve what. Local-admin-only
  credential and host operations remain unaffected.
- **Dependencies:** ADR-0007 P1.1–P1.8 (including P1.2/I15); existing allowlist/private-chat
  admission and per-chat state; schema v10 foundation. New Issue and mandatory ADR/security review
  covering identity, ownership, state sharing, notifications, and documentation/invariant updates.

### 15. Session export / snapshot

**Status:** Backlog / not implemented / not accepted scope.

- **Scope and UX:** `/export` delivers a file containing the last N messages of the current bound
  session, or writes to a controlled local file channel. Controlled delivery with size bounds;
  optionally a redaction/selection policy; document-before-buttons if any confirmation or action
  buttons are shown.
- **Security and privacy:** Allowlisted private chat with the owner only; current trusted project/session
  exact-location validation; bounded N and byte/output cap; single-attempt read with static errors.
  Treat exported content as sensitive: never log content, paths, or secrets; transcript/message
  content must not be persisted in SQLite/logs beyond existing delivery rules (no new export
  history/content table; outbox payload rules scrub on terminal state; any local file is
  service-private with restrictive permissions and removed after controlled retrieval). Redaction
  is best-effort and must not be claimed as a secret-detection guarantee. No arbitrary local file
  paths and no export of other sessions/projects; no shell or command injection; any confirmation
  buttons are one-time/TTL/owner-bound and show the full request/document context before buttons
  where relevant; respect I15 rate limits. No auto-replay.
- **Dependencies:** ADR-0007 P1.1–P1.8; P1.4/P1.6 trusted project/session binding; OpenCode
  message-read API from the existing adapter/spike; existing outbox document rules or separately
  reviewed controlled local channel; P1.2 rate limits. New Issue and ADR/security review for
  exporting message content and outbox/temp-file handling.

### 16. Multi-backend agent support (`AgentBackend` port + adapters)

**Status:** Backlog / not implemented / not accepted scope / not scheduled.

**Planning reference:** [Issue #129](https://github.com/code-warlord-dev/ghost-link/issues/129).
Future architecture only: it is not part of current ADR-0007 P1.7/P1.8 work or the Priority 0
interactive command input UX, and it does not change existing backlog priorities. Requires a
separately accepted "Multi-backend support" ADR and security review after the ADR-0007
single-poller cutover and final security gate; no implementation starts before that ADR.

#### Problem: different agent world models

Avoid making the core OpenCode-specific before adding other agent backends. A "universal
OpenCode-compatible" abstraction is a bad idea because agent backends differ fundamentally:

| Concept | OpenCode | Codex / Claude Code | Aider | Cursor-like |
| --- | --- | --- | --- | --- |
| Project | `location.directory` | Usually folder + git root | Git root | Workspace |
| Session | Explicit `session_id` + history | Thread/conversation | Almost always one per folder | Composer/Chat |
| Run | Explicit run + SSE events | Often just streaming | CLI process | Inside IDE |
| Permissions | Separate protocol | Different (sometimes y/n) | Often via CLI | IDE dialogs |
| Models | Per-location catalog | Own lists | Own lists | Own |
| API | HTTP + SSE (good) | HTTP/CLI/SDK mix | Mostly CLI | Often closed |

Use a clean port (`AgentBackend` trait) plus per-agent adapters instead so `ghost-linkd` core stays
about Telegram, allowlist, rate limits, chat state, outbox, commands, bridge mode, aliases/markers,
pending actions, queues, and security. Do not build a "universal OpenCode-compatible" layer.

#### Architecture

```text
ghost-linkd core (Telegram, allowlist, rate limit, chat_state, outbox,
                  commands, bridge-mode, aliases, markers, pending_actions)
        │  AgentBackend trait (port)
        ├── OpenCodeAdapter → OpenCode API
        ├── CodexAdapter → Codex API/CLI
        ├── ClaudeCodeAdapter → Claude Code
        └── AiderAdapter → Aider process
```

Core knows nothing about backend-specific HTTP endpoints, session ID formats, permission wire
shapes, or other backend specifics. Adapters own their worlds.

#### `AgentBackend` port operations

- **Identity:** `id()`, `display_name()`, `capabilities()`.
- **Projects/workspaces:** `list_projects()`, `resolve_project(name)` only from trusted config (no
  arbitrary user-supplied paths), and optional `validate_project`.
- **Sessions:** `list_sessions(project)`, `create_session(project, title?)`,
  `get_session(session)`, and `validate_session(session, expected_project)`.
- **Runs:** `prompt(session, PromptInput) -> RunRef`, `interrupt(run)`, and
  `get_run_status(run) -> RunStatus`.
- **Events:** `subscribe(session) -> EventStream`; the adapter handles reconnects internally and
  normalizes native events into `AgentEvent`.
- **Models (optional, may return `NotSupported`):** `list_models(project)`,
  `set_model(session, model)`, and `get_current_model(session)`; the core degrades gracefully and
  hides or refuses unsupported commands.
- **Permissions/forms (most varied):** `reply_permission(permission, decision)` and
  `reply_form(form_id, answers)`; the core decides and degrades gracefully when a backend cannot
  expose permissions via API, never bypassing security or `--auto`, and always failing closed.
- **Capabilities:** `BackendCapabilities`, for example `supports_bridge_mirror`,
  `supports_models`, `supports_permissions`, `supports_forms`, `supports_interrupt`, and
  `supports_session_list`. If `supports_bridge_mirror=false`, `/mode bridge` is unavailable or
  returns a clear static error.

#### Opaque refs and normalized types

- **Opaque refs:** `ProjectRef`, `SessionRef`, `RunRef`, and `PermissionRef` each contain
  `backend_id` + an `opaque` string. Core stores them but never parses `opaque`; only the adapter
  knows the format.
- **Normalized types:** `ProjectInfo`; `SessionInfo` (safe title/short_id/current/active/updated_at);
  `ModelInfo` (`provider/model` + variants/current) and `ModelRef`; `RunStatus` (`Queued`,
  `Running`, `WaitingPermission`, `WaitingForm`, `Succeeded`, `Failed`, `Interrupted`, `Unknown`);
  `PromptInput` (text, safe attachment metadata/temporary data URLs, delivery
  `Queue`/`InterruptAndSend`/`Normal`, and `MessageOrigin` `Telegram`/`Mirror`/`System`);
  `AgentEvent` (`RunStarted`, `RunProgress`, `RunFinished`, `PermissionRequired`, `FormRequired`,
  `Error` — no secrets or raw content) and `PermissionOption`; `BackendCapabilities`; and
  `EventStream`, an async trait with `next() -> Result<Option<AgentEvent>>` and clean close.

#### State and storage implications

- `chat_state` gains backend identity; selected project/session references are opaque:
  `backend_id`, `project_ref`, optional `session_ref`, `mode` (`pult|bridge`), and waiting state;
  existing Telegram chat binding fields evolve.
- Aliases become chat-scoped and keyed by `(backend_id, project_name, alias) -> session_ref`.
- Reverse-mirror cursors are keyed by `(chat_id, session_ref)` / backend-aware.
- Switching `backend_id` resets or safely handles session bindings and aliases for that chat (no
  silent cross-backend reuse).
- Requires a schema migration with verified backup, integrity/row checks, rollback, ADR, and
  security review; existing OpenCode data/state must be migrated or retained without breaking
  current sessions, aliases, or cursors.

#### Configuration direction (not approved yet)

```toml
[backends.opencode]
enabled = true
type = "opencode"
url = "http://127.0.0.1:4096"
# credentials via systemd

[backends.codex]
enabled = false
type = "codex"

[projects]
# legacy format may evolve, or:

[[workspaces]]
name = "backend"
backend = "opencode"
root = "/home/user/work/backend"   # only adapters that need root

[[workspaces]]
name = "experiments"
backend = "codex"
root = "/home/user/work/experiments"
```

The user still cannot provide arbitrary paths; only trusted configured entries are allowed.
Credentials remain systemd/local-admin only. Config validation is fail-fast with safe summaries and
no raw values or secrets.

#### Hard parts and open design questions

1. **Event model:** OpenCode has rich SSE; other backends may only stream text + final result. Core
   needs event normalization and limited capabilities.
2. **Permissions:** backends differ between a protocol, CLI y/n, or none; define fail-closed
   behavior and which commands/flows are available per backend. Never relax the no-`--auto` rule
   or permission security.
3. **Bridge-mode reverse mirror (TUI→Telegram):** depends on a history-read API; not all agents
   support it; capabilities are required and unavailability must be explicit.
4. **Session identity:** stable IDs vs "current conversation in folder"; `/resume`, aliases,
   session-switch markers, and mirror cursors behave differently per backend; keep core semantics
   deterministic and honest.
5. **Filesystem/project validation:** exact trusted root/directory per adapter; no canonicalization
   bypass; the user cannot supply arbitrary paths; no path leakage in logs or Telegram.
6. **Persistence/model fields:** never store model values persistently; per
   [`AGENTS.md`](../AGENTS.md), explicit owner approval is required for any model switch, with no
   automatic defaults or fallbacks; per-backend model support degrades statically.
7. **Multi-backend security/isolation:** OS users, credentials, and hardening per backend;
   plugin/CLI command execution is high risk and needs an ADR threat model before implementation.

#### Rollout order

1. Finish the current ADR-0007 single-poller plan (P1.7 host cutover/fallback/manual smoke
   recorded 2027-01-02; P1.8 security gate and P2 follow-ups remain pending).
2. Refactor the repository: introduce the `AgentBackend` port/trait and move current OpenCode code
   behind `OpenCodeAdapter` with zero behavior change; update tests and docs accordingly.
3. Write and accept a separate ADR "Multi-backend support" (port semantics, capability degradation,
   config/schema migration, security model, permissions/bridge limits).
4. Only then implement a second backend (likely Codex or Claude Code based on predictable API/CLI
   at that time) and fix port rough edges.
5. Later consider CLI-oriented Aider and others if needed.

#### Guardrails and non-goals

- No universal OpenCode-compatible layer; no pretending all agents support identical
  sessions/permissions/history.
- No implementation now and no scope creep into P1.7/P1.8 or the Priority 0 interactive command UX;
  record only as future planning.
- Preserve invariants I1–I15, allowlist/private-chat rules, local-admin-only credentials and host
  operations, no hardening relaxation, no `--auto`, one active run per session, no automatic
  prompt replay, fail-closed one-time TTL permissions/forms, exact trusted project/root config
  only, static safe errors/logs, and no secrets/paths/content in SQLite or logs.
- Core never parses opaque refs; switching backends resets bindings and aliases safely; adapters
  cannot accept arbitrary user paths.
- No code, config, or schema changes and no ADR acceptance before a separately accepted
  "Multi-backend support" ADR.

## Explicitly not doing now

The following are explicitly out of scope for this backlog and current work; each would need a
separate accepted ADR and security review, and several are rejected by existing decisions:

- **Automatic active TUI tab detection** — OpenCode has no reliable focused-tab/session API and
  automatic routing could send input to the wrong session (ADR-0007).
- **Multi-session multiplex in one chat** — one chat stays bound to one trusted project/session
  pair at a time; switching is explicit (ADR-0007).
- **Cloudflare Workers in the message path** — outbound-only long polling remains the transport
  (ADR-0005); optional Phase 5 heartbeat remains optional and not implemented.
- **Arbitrary shell execution from Telegram** — no universal remote shell; agent shell actions
  only through normal OpenCode permission confirmation.
- **Public or group chats** — allowlisted numeric `from.id` and private chats only (I1/I2).
- **Any feature requiring raw message content, media, or transcripts in SQLite longer than needed
  for delivery** — metadata-only persistence unless explicitly approved by ADR after privacy and
  security review.
- **Hardening relaxation** — no weakening of OS users, filesystem/systemd hardening,
  `ProtectHome=read-only`, `--auto` prohibition, or broad polkit exceptions; any change requires an
  accepted ADR and maintainer approval.

## Issue review checklist for any picked idea

Before implementation, the Issue/PR must state: which invariant(s) and ADR-0007 dependency apply;
whether any new metadata/schema migration is needed; callback/TTL/owner-binding design (if any);
outbox/dedupe behavior; rate-limit impact; logging/redaction and no-content evidence; exact trusted
project/session validation; whether an ADR and `security-check`/`isolation-check` run are required;
and explicit owner approval for any model/variant behavior. Until then, every item in this document
remains **backlog / not implemented / not accepted scope**.
