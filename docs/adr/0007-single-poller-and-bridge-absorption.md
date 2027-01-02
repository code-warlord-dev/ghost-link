# ADR-0007: Single-poller architecture and TUI bridge absorption

- **Status:** Accepted (partially amended by ADR-0008 for full-session mirror and unconditional Telegram-origin marker)
- **Date:** 2027-01-02
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#105](https://github.com/code-warlord-dev/ghost-link/issues/105),
  [ADR-0006](0006-media-attachments-albums-pdf-voice.md),
  [ADR-0008](0008-full-session-telegram-mirror.md),
  [owner guide](../../Мост_и_ghost-linkd.md),
  [Architecture](../architecture.md), [Security model](../security.md),
  [Runbook](../runbook.md)

## Context

GhostLink previously ran in a hybrid mode with two separate Telegram consumers for the same bot
token. The local TUI bridge (`ghostlink-telegram-bridge.py`) was an owner-user service outside
this repository and active by default; `ghost-linkd` is a system service under the `ghostlink` OS
user and was disabled/inactive at boot, started manually only for command or management windows
while the bridge was stopped. `opencode.service` runs as the `agent` OS user.

After the P1.7 host execution on 2027-01-02, the target host runs the release built from main
`d1f1e43` with SQLite schema v10 (migrated from v9) and P1.7 cutover completed: `ghost-linkd.service`
is enabled+active as the sole Telegram poller, `opencode.service` is enabled+active on loopback
`127.0.0.1:4096`, the owner local `ghostlink-telegram-bridge.service` is inactive+disabled as an
emergency-only fallback, and the legacy user-local OpenCode port `49374` is
stopped/decommissioned. The P1.5/P1.6 manual smoke was completed in the P1.7 pilot; voice remains
disabled/postponed (no `[voice]`), and the model (`opencode-go/deepseek-v4.1-flash`), no `--auto`,
10-rule OpenCode permission baseline, and hardening are unchanged. P1.8 security gate and
P2.1–P2.3 remain pending. The sanitized P1.7 report is published at
[2027-01-02 P1.7 cutover/fallback/reboot report](../isolation/2027-01-02-p17-cutover-reboot.md);
the earlier P0.1 report is at
[2027-01-02 media albums/PDF live verification](../isolation/2027-01-02-media-albums-pdf-live.md)
(Issue #102 closed by that docs-only PR).

The hybrid mode creates concrete architectural and operational problems:

- **One token, one poller.** Telegram Bot API allows only one active `getUpdates` long-polling
  consumer per bot token, and long polling is mutually exclusive with a webhook. Running the
  bridge and `ghost-linkd` together produces HTTP 409 Conflict responses, delayed or dropped
  updates, and unpredictable ownership because both sides keep separate offsets and state.
- **Manual handoff risk.** Switching ownership requires a quiet window, stopping one process,
  verifying it is inactive, starting the other, and remembering to switch back. Mistakes can
  leave the bot silent, start two pollers, interrupt active runs, split updates across two offsets,
  or lose an in-progress album held in bridge memory.
- **Stale and misleading command menu.** `ghost-linkd` registers Telegram commands with
  `setMyCommands`, while the bridge does not clear that menu. Under the bridge, `/projects` and
  other daemon commands are not recognized and are forwarded to the model as prompt text.
- **Unversioned bridge and missing unified controls.** The bridge is not versioned, tested, or
  reviewed in this repository. It has only local `/start` and `/help`; it has no project/session
  selector or session aliases, lacks daemon permissions/forms/stale-confirmation/queue/durable
  outbox behavior, and its cursor (`tui_seen.json`) is not session-aware.
- **No ingress rate limit.** The daemon accepts every allowlisted private update into inbox,
  parsing, and potentially backend/actions without a per-chat message or callback budget, leaving
  it exposed to accidental floods or loops from the owner account.
- **Fragmented media and recovery behavior.** Media parity was added to the local bridge
  operationally (Issue #99, outside the repository), but daemon media governance (ADR-0006
  limits, metadata-only persistence, stale handling, outbox delivery, log redaction) does not
  apply to bridge traffic.

Audit notes carried into this decision:

- OS isolation remains `ghostlink` for the daemon and `agent` for OpenCode, with systemd
  hardening unchanged. `ProtectHome=read-only` was required for trusted project paths under
  `/home`; symlink edge cases under that setting still need an explicit verification follow-up
  without relaxing hardening.
- The bridge's reverse cursor is currently a single `tui_seen.json` file without session
  identity; the new mirror must be session-aware and must bootstrap without forwarding history.
- The legacy bridge mirrored only new `type=user` text/images from its bound session, not
  assistant messages, and skipped Telegram-originated markers to avoid echo (P1.5 initially kept
  this restriction; ADR-0008 extends the daemon mirror to full-session user/assistant mirroring
  in both modes). It uses the local hostname in its signature, which must be replaced by an
  explicit configured `instance_label`.
- `systemd-inhibit` sleep locking remains honestly denied under the hardened service account
  (`exit_code=Some(1)`, no sleep lock, runs unaffected); this is accepted policy, with no broad
  polkit exception.
- Automatic active-tab detection and multi-tab multiplexing in one chat are rejected:
  OpenCode has no reliable API for the TUI's focused tab/session, focus is local UI state, and
  automatic routing could send content to the wrong session. One chat remains bound to one
  project/session pair at a time.

Doing nothing preserves manual handoffs, dual ownership risk, stale menus, an unversioned
critical bridge, and unbounded ingress.

## Decision

Make `ghost-linkd` the sole Telegram poller after cutover, absorb the local TUI bridge into a
per-chat `bridge` mode of the daemon (including bounded reverse user-message mirroring), and keep
the local bridge script only as a guarded emergency fallback outside the repository.

### 1. Single poller and per-chat modes

- After cutover, `ghost-linkd.service` is **sole poller**, `enabled` and `active`, and owns the
  Telegram bot token. There must be **no two pollers**: the local TUI bridge and `ghost-linkd`
  must never poll the same token concurrently, and the fallback script enforces this check.
- Each chat has a mode in `chat_settings`: `pult` (default) or `bridge`.
  - `pult` is the default for all existing and new chats through the v9→v10 migration/schema
    default and daemon fallback when a chat has no settings row.
  - `bridge` is entered only by an explicit `/mode bridge` command from the allowlisted owner in
    a private chat; `/mode pult` returns to the default mode. Both modes' commands are handled by
    the unified daemon; ordinary text/media are routed according to the mode.
  - In `bridge` mode without a bound session, ordinary input receives a static instruction to
    use `/resume` or `/new`; it does not create a session or send a prompt to the model.
- The local bridge script becomes an **emergency fallback only**, is `disabled` and not
  autostarted after cutover, and remains outside this repository. Normal operation must never
  need handoff between two pollers.
- Mode changes do not automatically switch projects/sessions or replay history; they emit a
  switch marker (section 7), update `/status`/`/help`, and start/stop mirror state as applicable.

### 2. Bridge inbound and unified UX

- Telegram input in `bridge` mode uses the same daemon pipeline as `pult` mode: allowlist and
  private-chat admission, ingress rate limiting, inbox-before-ack, stale confirmations,
  active-run busy handling (Queue/Interrupt), runs, one active run per session, permissions and
  forms with fail-closed one-time TTL controls, queueing, durable outbox, and media parity
  (albums, single PDF, opt-in voice per ADR-0006; voice remains disabled until separately
  opted-in and live-verified). No bridge-only shortcut bypasses daemon validation.
- Non-command text/media forwarded to the bound session carries the separate line marker
  `└─ Отправлено из Telegram` (amended by ADR-0008: the marker is appended in both `pult` and
  `bridge` modes). Slash commands are parsed and handled by the unified daemon in both
  modes and are not forwarded to the model; unknown commands get static replies. Captions/media
  markers never make a prompt execute commands or forms.
- Telegram-originated runs in `bridge` mode deliver their final answers through the **durable
  outbox** (existing retry/429/FIFO/dedupe behavior), not through a direct bridge reply. This is
  an explicit improvement over the old bridge, which sent direct `POST /api/session/.../prompt`
  with `delivery: "queue"` and direct Telegram replies, had no durable outbox/retry guarantee, no
  daemon permission/form buttons, no stale confirmation, and no shared inbox dedupe.
- `/status` and `/help` in both modes show the current mode, bound trusted project, bound session
  or alias (or `none`), and mirror state (for example `active`, `paused: session unavailable`, or
  `disabled` in `pult`/unbound state). They never show filesystem paths.
- Command menu lifecycle follows section 6 so the user never sees commands that do not work.

### 3. Reverse TUI→Telegram mirror

> **Amended by [ADR-0008](0008-full-session-telegram-mirror.md):** mirroring is active in both
> `pult` and `bridge` modes whenever a safe session is bound, includes finalized
> `type=assistant` text with a distinct signature and bounded origin/pagination dedupe, and
> the Telegram-origin marker is appended in both modes. The bounds, cursor, pause/resume,
> no-payload-persistence, and direct best-effort delivery rules below remain in force.

- In `bridge` mode, the daemon mirrors only **new `type=user` messages** from the chat's bound
  session. Text and images are supported: JPEG/PNG/WebP only, at most **4 images** per message,
  each at most **10 MiB**, with MIME and magic validation matching the daemon media rules.
  Unsupported attachments are skipped with a static log reason; no assistant, PDF, voice, audio,
  or arbitrary file content is mirrored from TUI to Telegram.
- Assistant messages are not mirrored. The only assistant output delivered to Telegram is the
  final answer/run notices of Telegram-originated runs through the durable outbox; side-channel
  assistant text typed in the TUI stays in OpenCode.
- Echo suppression skips messages originating from Telegram: the `└─ Отправлено из Telegram`
  marker, legacy marker/prefixes, daemon/legacy prompt IDs and provenance metadata (for example
  `msg_tg_<update_id>`), and own bot messages. Such messages are never forwarded back to Telegram.
- Reverse cursors are session-aware in `bridge_cursors`, keyed by `(chat_id, session_id)`. On the
  first bridge enable for a chat and on any bound-session change/switch, the cursor is
  bootstrapped/reset to the newest existing message (or empty marker) **without forwarding
  history**. Leaving `bridge` mode stops mirroring; re-entering with the same session resumes
  from its stored cursor without history replay. Idle sessions continue mirroring (an active run
  is not required).
- Polling configuration is in `[bridge]`: `mirror_poll_ms` default **1000** with valid range
  **750–5000**, fail-fast validation; mirror errors use backoff **1, 2, 4, 8, 15 s** capped at
  15 s; `max_concurrent_mirrors` defaults to **4** and globally bounds concurrent mirror tasks.
- If the bound session is deleted, returns 404, is archived, or its `location.directory` no
  longer matches the exact trusted project path, mirroring pauses. The daemon sends one static
  content-free notice per pause event, `/status` shows `paused: session unavailable`, and there
  is **no automatic switch** to another session. Mirroring resumes only after an explicit
  `/resume` (alias or session ID), `/new`, or mode change. There is no notice spam.
- Reverse delivery is **direct best-effort**, not the durable outbox: text is HTML-escaped and
  chunked to at most 4000 UTF-16 code units via `sendMessage`; validated images are sent via
  `sendPhoto` with escaped captions/signature, within the image bounds above. Transient failures
  use bounded in-memory retries; the cursor advances only after a message is delivered or
  permanently skipped (own/Telegram-origin/unsupported), while transient failures retain the
  cursor and back off rather than hot-looping.
  A crash or ambiguous send may duplicate at-least-once and a failed message may be lost on
  restart; no mirror payload is queued durably. Media bytes, base64 data URLs, and message
  content are never written to SQLite, logs, or `Debug`; only cursor IDs/timestamps are stored.
- Each mirrored message appends the italic signature
  `└─ Отправлено с <instance_label>.OpenCode.TUI`. `[bridge] instance_label` defaults to the
  static label `GhostLink`, is never auto-detected from the hostname, must be **1–32 safe
  characters** (`[A-Za-z0-9._-]`, fail-fast otherwise), and is rendered HTML-escaped. Logs never
  include the full signature plus message text.

### 4. Schema v10

SQLite schema v10 adds three tables while preserving all existing rows and tables:

```sql
CREATE TABLE chat_settings (
  chat_id INTEGER PRIMARY KEY,
  mode TEXT NOT NULL DEFAULT 'pult' CHECK (mode IN ('pult', 'bridge')),
  updated_at INTEGER NOT NULL
);

CREATE TABLE session_aliases (
  id INTEGER PRIMARY KEY,
  chat_id INTEGER NOT NULL,
  project_name TEXT NOT NULL,
  session_id TEXT NOT NULL,
  alias TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE (chat_id, alias),
  UNIQUE (chat_id, session_id)
);

CREATE TABLE bridge_cursors (
  chat_id INTEGER NOT NULL,
  session_id TEXT NOT NULL,
  last_message_id TEXT,
  last_created INTEGER,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (chat_id, session_id)
);
```

- `session_aliases.alias` must match `[a-z0-9][a-z0-9_-]{0,31}` (validated in the application and
  enforced at the database boundary where practical). `project_name` is a trusted config key, not
  a filesystem path; `session_id` is a validated safe session ID. Uniqueness is per chat for both
  `alias` and `session_id`.
- The v9→v10 migration is stepwise and transactional, preserves all existing rows/tables, and is
  gated by a **mandatory verified pre-migration backup** (service-private/root-only, `0600`,
  opened read-only to confirm schema 9, integrity, and expected row counts before migrating).
- After migration the daemon performs `PRAGMA integrity_check`, `PRAGMA quick_check`, compares
  row counts for existing tables, and verifies that existing v9 `attachment_json` metadata still
  reads/decodes correctly (both v2 lists and legacy single-image objects). Any check failure
  aborts startup and requires restoring the pre-v10 backup.
- `scripts/health-check.py` defaults to expected schema **10** and supports
  `--expected-schema 9` for rollback/transition verification. Rolling back requires restoring the
  pre-v10 backup database; the old binary is not required or expected to understand schema 10.

### 5. Ingress rate limits and invariant I15

Add `[rate_limits]` configuration with initial defaults:

| Bucket | Capacity | Refill | Scope |
| --- | --- | --- | --- |
| Message | 20 | 30/min | Per allowlisted private chat; text, media, and non-emergency updates |
| Callback | 12 | 12/min | Per allowlisted private chat; callback queries/actions |
| Emergency | 5 | 5/min | Per allowlisted private chat; `/cancel` and `/stop`, independent bucket |

The initial `[rate_limits]` keys are `message_capacity = 20`,
`message_refill_per_min = 30`, `callback_capacity = 12`,
`callback_refill_per_min = 12`, `emergency_capacity = 5`, and
`emergency_refill_per_min = 5`.

- Rate limiting is applied **after allowlist/private-chat admission** and **before** inbox
  insertion, command/form parsing, backend calls, or Telegram actions. Over-limit updates are
  dropped without inbox rows, later parsing, backend calls, or actions; offsets advance so
  Telegram does not redeliver them. At most **one static warning per chat per 60-second window**
  is allowed for over-limit drops, sent directly best-effort without content. Logs contain static
  counters/statuses only, never message text or command arguments.
- An album media group reserves **one message token per `(chat_id, media_group_id)`**, not one per
  item, and members covered by the reservation do not consume additional tokens. If no token is
  available, the group is dropped without inbox/actions/backend according to the same rule.
- Bucket maps and album reservations are bounded in memory with idle GC/eviction and are reset on
  daemon restart. An over-limit drop is not persisted; no unbounded map grows from arbitrary chat
  or group IDs.
- Configuration changes use the config file plus a standard service restart; no rebuild is
  required and no live reload is in scope. Invalid values fail `--check-config`/startup fast
  without logging raw values.
- **New security invariant I15:** ingress rate limits are enforced after allowlist/private
  admission and before inbox/parse/backend/actions with per-chat message, callback, and
  independent emergency buckets (defaults 20 capacity / 30 per minute, 12 / 12 per minute, 5 / 5
  per minute), one message token per `(chat_id, media_group_id)`, at most one static warning per
  60-second window, no content logs, bounded in-memory maps/GC, config via file + restart, and
  reset on restart.

### 6. Command-menu lifecycle

- The daemon calls Telegram `setMyCommands` scoped to the owner chat (`BotCommandScopeChat`) on
  startup ready and whenever the mode or command list changes. It registers only commands that
  actually work in the unified daemon; because both `pult` and `bridge` modes are served by the
  daemon, both modes' commands are implemented and advertised, and no non-working command is ever
  shown.
- On graceful shutdown the daemon clears/deletes the scoped command menu with a bounded timeout
  (best-effort, does not block shutdown indefinitely). The fallback script also clears the menu
  at its start before polling. A crash can leave the menu visible until the next daemon start or
  fallback clear; this is documented as a best-effort crash edge, while normal operation never
  leaves non-working command hints.
- Menu API failures are logged with static status only and do not crash the daemon; the menu is
  refreshed on the next ready/mode/command-list event.

### 7. Session aliases and switch markers

- Commands (owner private chat only, in both modes):
  - `/alias <name>` — assign an alias to the currently bound session.
  - `/alias <name> <session-id>` — validate the session and assign the alias after validation.
  - `/aliases` — list aliases for the current chat with their trusted project and safe labels.
  - `/unalias <name>` — remove an alias in the current chat.
  - `/resume <alias|session-id>` — resolve an alias (or validate a session ID) and resume it.
  - `/sessions` — show sessions of the current trusted project with alias or short safe session
    ID labels, not paths.
- Alias validation happens **before saving and before resolving**: the session ID must be a safe
  session ID, and the fetched session's `location.directory` must exactly match the current
  trusted project's configured directory (no canonicalization, no user paths). Aliases are
  chat-scoped, store the trusted `project_name`, and cannot cross projects or bypass existing
  `/resume` checks (active-run blocking, idle/active verification, fail-closed errors). Invalid,
  duplicate, or other-project aliases get static replies without changing binding. Raw paths are
  never accepted or shown.
- On every successful `/project`, `/resume`, `/new`, and bound-session or mode change, send one
  informational marker through the durable outbox:
  `─── переключено на <project> / <alias или короткий id> ───`, where `<project>` is the trusted
  project name and the session part is the alias or bounded short ID (or `none` when no session
  is bound). Markers are sent only on success, never on failures, and are never sent to the model
  or added to a prompt. Chat history above the marker is treated as archive for the previous
  binding; the marker itself is not logged with its content.

### 8. Emergency fallback script safeguards

- After cutover the local bridge script is emergency-only, `disabled` and not autostart, and
  remains operationally outside this repository. Its safeguards are mandatory:
  - On start, if `ghost-linkd.service` is active or the daemon single-instance lock is held, it
    logs a static reason, sends a static Telegram warning, and exits non-zero. It **never stops or
    signals the daemon** and never starts polling.
  - If the daemon is inactive and the lock is free, it acquires its own single-instance lock,
    clears the Telegram command menu, sends an explicit static warning that fallback is active,
    the daemon is stopped, the menu was cleared, and the owner should stop the fallback and
    enable/check the daemon afterwards, and only then begins polling.
- P1.7 fallback evidence (2027-01-02): the owner-local script outside the repository was updated
  with backups outside the repository, passed 16 loopback mock tests, refused with exit 3 while
  the daemon was active (static warning, daemon PID/state unchanged), and on the inactive path
  acquired its own lock, cleared the scoped Telegram menu, sent the static fallback-active
  warning, and started the forwarder/poller; the daemon then restarted cleanly with 16 commands
  and no crash notice. The lock-file check is best-effort under OS isolation (service/process
  detection covers a live daemon), and the fallback's own OpenCode service/session configuration
  still targets the retired legacy local port and must be re-pointed to `4096` or retired before
  relying on fallback (keep the primary daemon active meanwhile). The fallback remains a
  temporary emergency path and is retired later.

### 9. Security and operations

- Existing invariants **I1–I14** remain in force unchanged; **I15** (section 5) is added. Every
  implementation PR updates `docs/security.md` and evidence as needed.
- OS users remain `ghostlink` (daemon) and `agent` (OpenCode). No systemd unit hardening is
  relaxed; `ProtectHome=read-only` stays with `/home` non-writable and OS permissions/ACLs as the
  boundary. Symlink edge cases under `ProtectHome=read-only` are verified in P2.1 without
  weakening hardening.
- No raw media bytes, base64/data URLs, extracted PDF text, or voice transcripts enter SQLite,
  logs, or `Debug`; existing prompt/caption text storage and outbox rules remain as documented.
  Logs keep identifiers/static statuses/counts only; reverse mirror text/full signature is never
  logged.
- Exact trusted project paths only; no user-supplied paths; aliases and `/resume` validate exact
  `location.directory` and trusted project before saving/resolving; no paths in replies.
- Permissions/forms stay fail-closed, one-time, user/chat-bound, and TTL-bounded; prompts are
  never replayed automatically after failure; one active run per session; single-instance lock
  protects the daemon and fallback mutual exclusion. Secrets stay in systemd credentials.
- All host operations (sudo, config, migrations, backups, cutover, rollback, credentials) are
  **local admin console only**, never via Telegram. Telegram never receives secrets, real IDs
  beyond operationally required display, hostnames, private paths, raw logs, or message content.
- `systemd-inhibit` honest denial is accepted: no broad polkit exception and no hardening
  relaxation; runs and final delivery never depend on sleep lock. Any future narrow exception
  requires security review and live verification (P2.2).
- Outbound reverse mirror is limited to the owner's bound session user messages: bounded images
  only (JPEG/PNG/WebP, max 4, ≤10 MiB each, magic-validated), escaped/chunked text, configured
  `instance_label` signature, no assistant/PDF/voice/audio, snapshot of cursor and echo
  suppression as above. (Amended by ADR-0008: both modes and finalized assistant text are
  included with bounded origin dedupe and a distinct assistant signature.)

### 10. Phased delivery, migration, cutover, and rollback

Phased plan (each P1/P2 item is a separate atomic Issue/PR unless noted; docs-only ADR first):

| Step | Status | Scope and gate |
| --- | --- | --- |
| P0.1 | Done | Media deploy/live verification on release `f5d64a4`: albums and PDF live-verified; voice postponed/disabled (config pre-media, no `[voice]`); schema v9; [report](../isolation/2027-01-02-media-albums-pdf-live.md) |
| P0.2 | Done | Accepted this ADR: single-poller architecture and bridge absorption; index/state/docs only; no code/config changes |
| P0.3 | Done | Stabilized flaky SSE reconnect test (`c5010c3`, Issue #107/PR #108); no scope creep, secret, or hardening changes |
| P1.1 | Done | Schema v10 migration, mandatory verified pre-migration backup, `integrity_check`/`quick_check`/row counts/legacy `attachment_json` read verification, health-check default 10 plus `--expected-schema 9`, tests/docs (Issue #109/PR #112, `51a4884`) |
| P1.2 | Done | `[rate_limits]` config/defaults, I15 enforcement after admission before inbox/parse/backend/actions, album one-token rule, bounded maps/GC, tests/logs (Issue #117/PR #118, `7643024`) |
| P1.3 | Done | Scoped command-menu lifecycle: ready/mode/command-list `setMyCommands`, graceful-shutdown delete with bounded timeout, fallback clear, tests (Issue #119/PR #120, `60c92a1`) |
| P1.4 | Done | Bridge inbound: per-chat `pult`/`bridge`, `/mode`, bridge-without-session guidance, daemon pipeline, `└─ Отправлено из Telegram`, outbox final answers, `/status`/`/help` fields, media parity (Issue #121/PR #122, `0a3cf7e`) |
| P1.5 | Done | Reverse mirror: session-aware cursors/bootstrap, user text/images bounds/magic, signature/`instance_label`, echo skip, pause/unavailable handling, poll/backoff/concurrency config, no leaks (Issue #123/PR #124, `6583ac5`); mandatory manual smoke completed in P1.7 pilot |
| P1.6 | Done | Aliases (`/alias`, `/aliases`, `/unalias`, `/resume <alias or id>`, `/sessions` labels) and switch markers via outbox; no model/prompt marker leakage (Issue #125/PR #126, `c957b0c`); pilot checklist completed in P1.7 |
| P1.7 | Host executed (2027-01-02); P1.8 pending | Cutover and fallback safeguards executed from the local admin console: release from main `d1f1e43`, schema v10 migration with verified pre-v10 backup, pilot manual smoke (P1.5/P1.6 checklists), bridge disable + `ghost-linkd` enable/start as sole poller, legacy port `49374` retired, owner TUI routing to `4096` (operational issue #133), fallback safeguards/smoke (operational issue #132), reboot smoke all PASS, rollback readiness (backup verified; destructive rehearsal not executed). Report: [P1.7 host cutover/reboot](../isolation/2027-01-02-p17-cutover-reboot.md) |
| P1.8 | Pending | Final security gate: I1–I15 review, security/isolation checks, log/SQLite scans, no secrets/hardening changes, record sanitized evidence |
| P2.1 | Pending | Verify `ProtectHome=read-only` symlink edge cases under `ghostlink`; document/mitigate without hardening relaxation |
| P2.2 | Pending | Reconfirm `systemd-inhibit` honest-denial policy (or narrow reviewed exception only with security review + live verification) |
| P2.3 | Pending | Docs/health-check cleanup after cutover: runbook, guide, remaining hybrid references, health-check expectations, retire fallback later (re-point fallback OpenCode config to `4096` or retire it) |

The deploy and verification order, restricted to the local admin console, is:

1. Merge P0.3 and P1.1–P1.6 with green CI; run the mandatory P1.5 manual smoke and required
   security reviews before cutover.
2. Back up the current binary, unit/config, and database in a root-only/service-private location;
   create and verify the pre-v10 database backup (read-only open, `integrity_check`,
   `quick_check`, schema 9, row counts). Verify `--check-config` as `ghostlink` with the new
   config (`[rate_limits]`, `[bridge]` defaults, `[voice]` still absent/disabled unless separately
   approved) and confirm no model changes.
3. In a quiet local-admin window, stop the local bridge (owner `systemctl --user stop`), verify
   `ghost-linkd` is inactive and its lock is free, and confirm `opencode.service` is active.
   Ensure no active run is in flight or stop gracefully.
4. Deploy the new release/unit/config, start `ghost-linkd.service` as a pilot with the bridge
   stopped, verify `READY`, clean logs (no WARN/ERROR), schema 10 checks passed, migration row
   checks and legacy `attachment_json` read verification passed, and health-check with
   `--db`/expected schema 10 passes. Keep the local bridge stopped.
5. Run the bounded pilot verification in the owner private chat: `/status` default `pult`,
   scoped menu only working commands, `/projects`/`/project`/`/new`/`/resume`, aliases and switch
   markers, `/mode bridge` inbound with marker and outbox final answer, permissions/forms/queue/
   stale flows, reverse mirror text/images with signature, no echo/assistant mirror, pause/
   resume behavior, rate-limit limits/warning, graceful-stop menu clear, and fallback refusal
   while the daemon is active.
6. Cut over ownership: disable and stop the owner bridge service
   (`systemctl --user disable --now ghostlink-telegram-bridge.service`), then enable and start
   `ghost-linkd.service` (`systemctl enable --now ghost-linkd.service`); confirm exactly one
   enabled+active poller (`ghost-linkd`), bridge inactive+disabled, OpenCode active+enabled.
7. Reboot smoke: reboot in the local-admin window and verify `opencode.service` and
   `ghost-linkd.service` are enabled+active, bridge is inactive+disabled, health-check (including
   read-only DB schema 10) has no FAIL, one poller owns the token, default mode is `pult`, clean
   stop marker/shutdown behavior is expected, and logs contain no secrets/content leaks.
8. Complete the P1.8 security gate and record sanitized evidence. Only then declare cutover
   complete; any failed gate triggers rollback.

The rollback strategy is: stop `ghost-linkd` gracefully (SIGTERM; never leave two pollers). Restore
the verified pre-v10 database backup over the schema-10 database with correct owner/permissions,
verify integrity and schema 9, and restore the previous binary/unit/config as required. The old
binary is not required to understand schema 10, so schema rollback must happen via the backup
before the old release runs. During rollback/transition use
`scripts/health-check.py --expected-schema 9`. Re-enable the local bridge only via the fallback
single-poller procedure after the daemon is stopped; verify OpenCode and exactly one poller.
Data written after the backup is lost on rollback; this is an accepted local-admin recovery
trade-off.

P1.7 host execution was completed on 2027-01-02 (release from main `d1f1e43`, schema v10,
cutover/fallback/reboot evidence in
[the P1.7 report](../isolation/2027-01-02-p17-cutover-reboot.md)); repository readiness from
Issue #128 remains the supporting `scripts/health-check.py --mode cutover` and runbook section.
Cutover is **not** declared complete or production-ready while the P1.8 security gate (I1–I15)
and P2.1–P2.3 remain pending. The destructive rollback rehearsal was not executed in production
(would discard post-backup data); the schema-9 pre-v10 backup was verified read-only with
integrity/`quick_check` ok, and the rollback procedure plus `--expected-schema 9` are documented
and tested. The guarded fallback remains disabled/no-autostart and requires its own OpenCode
target to be re-pointed to `4096` (or retired) before relying on it; keep the primary daemon
active meanwhile.

### 11. Non-goals

Out of scope for this decision and its implementation PRs: automatic active-tab/session detection
without a reliable API; multi-tab multiplexing of several tabs/sessions in one Telegram chat;
multiple bot tokens or multiple users (one allowlisted owner stays); local Whisper/STT engines;
raw PDF/audio prompt files or OCR; outbound bot media attachments except bounded reverse mirror
images; optional Phase 5 Cloudflare heartbeat; any systemd hardening relaxation or broad polkit
exception; and live config reload (rate-limit/bridge config uses file + restart).

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Keep the local bridge as a second poller alongside `ghost-linkd` | One bot token allows one `getUpdates` consumer; concurrent polling causes HTTP 409 Conflict, dropped/delayed/misrouted updates, and split offsets/state. |
| Repository bridge peer process with its own ownership | Still two pollers on one token or a second competing state machine; adds IPC/complexity without removing handoff risk or unifying commands/media/outbox. |
| Automatic active-tab routing from the TUI | OpenCode exposes no reliable focused-tab/session signal; local focus changes could send prompts to the wrong session, leak content, or bypass explicit binding/confirmation. |
| Multi-tab multiplex in one chat | Breaks the simple one-chat/one-project/session binding, complicates active-run, confirmation, stale-action, and status semantics, and has no demonstrated need. |
| Multiple bots/tokens or multiple users | More secrets, credentials, state, and operational surface; current threat model and allowlist are explicitly single-owner. |
| External gateway/webhook relay | Conflicts with outbound-only long-polling (ADR-0005) and direct OpenCode API decisions, adds external secret/data surface and availability dependency. |
| Keep the current bridge-only hybrid indefinitely | Leaves unversioned code, stale commands, no aliases/rate limit, manual handoff failure modes, and no unified permissions/forms/outbox for bridge traffic. |

## Consequences

### Positive

- One well-defined poller (`ghost-linkd`) eliminates 409 conflicts and manual handoff failure
  modes; `ghost-linkd` owns commands, media, permissions/forms, queue, and outbox in both modes.
- Bridge traffic gains daemon admission, rate limits, stale/busy handling, durable outbox final
  answers, metadata-only media governance, and consistent redaction instead of a separate script
  pipeline.
- Reverse mirroring remains available for user text/images with session-aware cursors, explicit
  instance label, bounded polling/concurrency, no echo, and bounded validation.
- Rate limits protect ingress and backend/action paths while preserving emergency `/cancel` and
  `/stop` capacity; aliases and switch markers improve session navigation without exposing paths.
- Schema v10 has a concrete backup/verification/rollback plan and health-check transition support.

### Negative

- Schema v10 requires an operational migration with verified backup, integrity/row/attachment
  checks, and restore-based rollback; post-backup data is lost on rollback, and old binaries do
  not read schema 10.
- `ghost-linkd` becomes the single critical Telegram path: daemon outages affect both `pult` and
  `bridge` modes until the guarded fallback is deliberately started.
- Reverse mirroring is best-effort direct delivery, not durable: a crash/ambiguous send can
  duplicate or lose mirror messages; P1.5 did not mirror assistant messages (amended by
  ADR-0008: finalized TUI-origin assistant text is mirrored with bounded origin dedupe, while
  Telegram-originated final answers remain outbox-only).
- Rate limiting intentionally drops over-limit updates with at most one static warning; bridge
  mode adds per-session polling load bounded by `max_concurrent_mirrors`/poll interval.
- The emergency fallback script remains an out-of-repository operational dependency until
  retired; `ProtectHome=read-only` symlink verification, `systemd-inhibit` honest denial remain
  explicit operational caveats, and voice stays disabled/postponed until separately verified.

### Follow-up

- Implement P0.3 and P1.1–P1.8 as separate atomic Issues/PRs in the stated order; each updates
  tests, architecture/configuration/runbook/security docs as applicable and preserves I1–I15.
- Complete P1.8 final I1–I15 security gate with sanitized evidence, then P2.1 ProtectHome
  symlink verification, P2.2 systemd-inhibit policy confirmation, and P2.3 documentation/
  health-check cleanup and fallback retirement/re-pointing. The P1.7 host execution report is
  [published](../isolation/2027-01-02-p17-cutover-reboot.md); the earlier P0.1 report is
  [the P0.1 media report](../isolation/2027-01-02-media-albums-pdf-live.md).
- P1.5 manual mirror smoke and P1.6 pilot checks were completed in the P1.7 pilot; P1.7
  pilot/cutover/fallback/reboot evidence is recorded, while P1.8 security gate and P2.1–P2.3
  remain pending.

## References

- [Issue #105: ADR-0007 single-poller architecture and bridge absorption](https://github.com/code-warlord-dev/ghost-link/issues/105)
- [Issue #128: prepare cutover health-check mode and P1.7 runbook](https://github.com/code-warlord-dev/ghost-link/issues/128)
- [P1.7 host cutover, fallback, and reboot operational report](../isolation/2027-01-02-p17-cutover-reboot.md)
- [ADR-0006: Media attachments for albums, PDF, and voice](0006-media-attachments-albums-pdf-voice.md)
- [Owner guide: bridge, ghost-linkd, and session selection](../../Мост_и_ghost-linkd.md)
- [Architecture](../architecture.md), [Security model](../security.md), and
  [Runbook](../runbook.md)
- [ADR-0004: Direct OpenCode V2 HTTP API backend](0004-direct-opencode-api-backend.md) and
  [ADR-0005: Outbound-only Telegram long polling](0005-telegram-long-polling-transport.md)
