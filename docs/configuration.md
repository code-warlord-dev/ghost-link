# Configuration

GhostLink reads non-secret runtime settings from a TOML file and validates them at startup. Invalid
configuration stops `ghost-linkd` before any runtime work begins. Credentials are never stored in
this file; their delivery is described in [Secrets](secrets.md).

## Quick start

The repository ships a safe template with placeholder values in
[`config/ghost-link.example.toml`](../config/ghost-link.example.toml):

```bash
cp config/ghost-link.example.toml config/ghost-link.local.toml
# Edit config/ghost-link.local.toml: set your numeric Telegram user ID and real project paths.
```

`config/*.local.toml` is git-ignored. Validate a configuration without starting anything:

```bash
cargo run -p ghost-linkd -- --config config/ghost-link.local.toml --check-config
```

Start the daemon:

```bash
cargo run -p ghost-linkd -- --config config/ghost-link.local.toml
```

Without `--check-config`, the daemon prepares the state directory (`0700`), acquires the
single-instance lock, opens and migrates the SQLite store (repository schema v10; deployed target
host migrated from schema v9 to v10 in P1.7 on 2027-01-02), loads the Telegram bot token
and OpenCode password, calls `deleteWebhook`, synchronizes the scoped `setMyCommands` menu for
positive allowlisted owner private chats best-effort, records lifecycle markers, starts
the durable outbox worker and best-effort sleep inhibitor monitor, and runs Telegram long polling
alongside an OpenCode SSE subscription with reconnect and reconciliation. Commands, text, image,
multi-image album, single PDF document, and opt-in voice message prompts (photos and JPEG/PNG/WebP
image documents; single `application/pdf` with bounded local `pdftotext` extraction; single
Ogg/Opus `voice` with explicit `[voice] transcription_model` and bounded experimental
transcription; optional captions), streaming
drafts, native
draft Stop, permissions/forms, trusted projects/sessions/models/variants, durable outbox delivery,
stale-update confirmation, gap reporting, and open-confirmation reconciliation are implemented and
mock-tested (see [Roadmap](roadmap.md)). The OpenCode backend is not required to be
reachable at startup; honest errors are returned while it is offline. `--check-config` remains
side-effect free: it validates the configuration and logs the safe summary without touching the
state directory, lock, credentials, network, or lifecycle markers.

The example file itself keeps placeholder values and fails `--check-config` until its project path
exists; copy it locally and edit it for testing.

### CLI options

| Option | Environment fallback | Description |
| --- | --- | --- |
| `--config <PATH>` | `GHOSTLINK_CONFIG` | Path to the TOML configuration file. Required unless the environment variable is set. |
| `--state-dir <PATH>` | `GHOSTLINK_STATE_DIR` | State directory for the SQLite database and instance lock. When omitted, uses the first non-empty `STATE_DIRECTORY` entry (systemd `StateDirectory=ghostlink`), then `XDG_STATE_HOME/ghost-link`, then `$HOME/.local/state/ghost-link`. |
| `--check-config` | — | Validate the configuration, log the safe summary, and exit with status 0 on success. |
| `--help`, `--version` | — | Show usage or version information. |

On any read, parse, or validation error, `ghost-linkd` logs a concise error and exits non-zero.
Errors keep the configuration file path for context but never echo URL credentials or project paths.

The resolved state directory is created if missing and restricted to `0700` on Unix; it contains
`ghost-link.db` (SQLite state database) and `ghost-link.lock` (single-instance lock, `0600`).
Starting a second daemon against the same state directory fails cleanly without polling.

## Schema

```toml
[telegram]
# Numeric Telegram user IDs allowed to control the bot. Required, non-empty, unique, > 0.
allowed_user_ids = [123456789]

[opencode]
# Local OpenCode server base URL. Required. http/https on loopback only.
url = "http://127.0.0.1:4096"

[projects]
# Trusted project allowlist: name = absolute existing directory (not "/"). Required, non-empty.
ghostlink = "/home/owner/projects/GhostLink"

[timeouts]
# Optional section; defaults shown apply when omitted. Values are seconds and must be > 0.
http_request_secs = 15
confirmation_ttl_secs = 300
stale_message_secs = 300

[rate_limits]
# Optional section; defaults shown apply when omitted. Configuration is loaded only at startup
# (edit the file and restart ghost-linkd; no live reload). enabled = false bypasses limits for
# rollback. Capacities are 1-1000; refill rates are per minute in 1-10000.
enabled = true
message_capacity = 20
message_refill_per_min = 30
callback_capacity = 12
callback_refill_per_min = 12
emergency_capacity = 5
emergency_refill_per_min = 5

[bridge]
# Optional section; defaults shown apply when omitted. Reverse TUI→Telegram mirror settings.
# mirror_poll_ms is 750-5000; max_concurrent_mirrors is 1-32; instance_label is 1-32 ASCII
# characters from [A-Za-z0-9._-] (never auto-detected from the hostname).
mirror_poll_ms = 1000
max_concurrent_mirrors = 4
instance_label = "GhostLink"

[voice]
# Optional section. Voice transcription is disabled by default and when unset/empty.
# Set a plain provider/model reference (no variant, whitespace, URL, or path syntax) to opt in.
# transcription_model = "provider/model"
```

### Schema v10 state scaffolding and migration safety

Repository code implements SQLite schema v10 (Issue #109 / ADR-0007): `chat_settings` (per-chat
`pult`/`bridge` mode, default `pult`), `session_aliases` (per-chat trusted project name, validated
session ID, and lowercase alias with uniqueness per chat for alias and session), and
`bridge_cursors` (session-aware `(chat_id, session_id)` cursor with optional bounded message ID
and non-negative timestamp). All three tables store metadata only: no message content, prompt
text, file bytes, base64, extracted text, transcripts, or filesystem paths. The schema step itself
adds no daemon behavior; later repository issues use these tables without changing the schema:
ingress rate limits in Issue #117/I15 (`[rate_limits]` below), the scoped command-menu lifecycle
in Issue #119, pult/bridge `/mode` inbound routing (reading/writing `chat_settings`) in Issue #121,
the bounded reverse TUI→Telegram mirror (using `bridge_cursors` metadata only) in Issue #123, and
chat-scoped session aliases plus durable switch markers (using `session_aliases` metadata only) in
Issue #125/P1.6. None of these later issues changed schema v10; the target host was migrated to
schema v10 and deployed with these P1.1–P1.7 changes in P1.7 on 2027-01-02 (release from main
`d1f1e43`; see the [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md)).
Alias commands add no TOML configuration fields and no migration.

For file-backed databases older than schema v10, the store first creates (or reuses) a
deterministic verified pre-migration backup at `<db_path>.pre-v10.bak` with mode `0600`. The
backup is opened read-only and must match the source schema version, `PRAGMA quick_check = ok`,
`PRAGMA integrity_check = ok`, and pre-migration table row counts; an existing backup is verified
and reused, and a corrupt, mismatched, or otherwise invalid existing backup is refused safely,
leaving the live database at schema v9. The v9→v10 migration then runs inside a transaction and
performs post-migration `quick_check`, `integrity_check`, row-count preservation, and legacy
`attachment_json` decode validation (v2 lists and legacy v9 single-image objects). Any failure
rolls back the transaction so the live database stays at schema v9 and the verified backup
remains available for restore; fresh databases create schema v10 directly without a backup, and
already-v10 databases reopen idempotently without touching any backup. In-memory test stores skip
only the file-backed backup requirement because they have no persistent file.

Rollback from schema v10 requires restoring `<db_path>.pre-v10.bak` over the database with correct
service ownership and `0600` permissions (after stopping `ghost-linkd`), verifying integrity and
schema 9, and running `scripts/health-check.py --mode hybrid --expected-schema 9` for the
transition; data written after the backup is lost. Health-check defaults to expected schema 10 and
verifies the presence of the three v10 tables when expected schema is at least 10; `--mode
hybrid` is the default/rollback mode and `--mode cutover` validates post-cutover sole-poller
state. The target host executed P1.7 on 2027-01-02: release from main `d1f1e43`, schema v9→v10
migration with verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`, cutover and
reboot health checks PASS, rollback readiness verified (destructive rollback rehearsal not
executed in production). See the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md) and the
[operator runbook](runbook.md#p17-cutover-reboot-smoke-fallback-safeguards-and-rollback-local-admin-console-only-executed-2027-01-02).

Root and section fields are strict: unknown keys are rejected at parse time, so typos fail fast
instead of being silently ignored.

## Validation rules

### `telegram.allowed_user_ids`

- Required and non-empty.
- Numeric Telegram user IDs only; every ID must be greater than `0`.
- Duplicate IDs are rejected.
- Only these users can command the bot (subject to the numeric `from.id` allowlist invariant in
  [Security model](security.md)).

### `opencode.url`

- Required absolute URL parsed with the WHATWG URL parser (`url::Url`).
- Scheme must be `http` or `https`.
- Host must be loopback: `localhost` (case-insensitive), an IPv4 address in `127.0.0.0/8`, or IPv6
  `::1`. Non-loopback hosts are rejected.
- Embedded credentials (username or password in the URL) are rejected; error messages never include
  the raw URL.
- Query strings and fragments are rejected.
- Only an empty or `/` path is allowed. The URL is stored normalized with path `/` (for example
  `http://127.0.0.1:4096` becomes `http://127.0.0.1:4096/`).

### `projects`

- Required non-empty table mapping project names to directories.
- Project names must be 1–64 characters, non-empty, and contain no whitespace or control characters.
- Each value must be an absolute path to an existing directory (not a file) and must not be the
  filesystem root `/` or resolve to it.
- Only projects listed here are trusted; user-supplied paths are never accepted by commands.
- The selected project defaults to the first project in this map in sorted-name order (`BTreeMap`
  order); `/project <name>` selects another exact configured key (path-like or unknown arguments
  are rejected) and `/new` or plain-text auto-create sends that project's configured path as
  OpenCode `location.directory`. The configured path string is passed and compared as-is (no
  canonicalization); stale saved project names fall back to the sorted default.

### `timeouts`

- The section is optional; defaults are `http_request_secs = 15`, `confirmation_ttl_secs = 300`, and
  `stale_message_secs = 300`.
- Every value must be greater than `0`.
- `timeouts.confirmation_ttl_secs` is the lifetime of busy-session Queue / Interrupt-and-send
  actions, permission and form buttons, and stale-message Send anyway / Discard confirmations.
- `timeouts.stale_message_secs` is the age threshold for inbound `message.date` values: messages
  older than this (strictly `now - message.date > stale_message_secs`; future timestamps are not
  stale) are not executed silently and require Send anyway / Discard confirmation.
- The offline gap report threshold is fixed at 24 hours (86,400 seconds) and is reported once on
  the first successful poll after a longer gap.

### `rate_limits`

- Optional section with `deny_unknown_fields`; absent fields use the defaults
  `enabled = true`, `message_capacity = 20`, `message_refill_per_min = 30`,
  `callback_capacity = 12`, `callback_refill_per_min = 12`, `emergency_capacity = 5`, and
  `emergency_refill_per_min = 5`. `enabled = false` disables ingress rate limiting for rollback
  without removing the section.
- Capacities are integers in `1..=1000`; refill rates are integers per minute in `1..=10_000`.
  Zero, negative, out-of-range, wrong-type, or unknown values fail `--check-config`/startup fast
  without echoing raw values or unknown field names. The safe loaded-config summary logs only
  `rate_limits_enabled` and the seven numeric limits.
- Buckets are per `(from_id, chat_id)` and independent for Message (text, media, non-emergency
  commands including `/mode` in both modes), Callback (callback queries), and Emergency (`/cancel`
  and `/stop`, including an optional valid `@bot` suffix and no extra arguments). Refill is
  continuous per second from the per-minute rate. Album media groups reserve one Message token per `(chat_id, media_group_id)`
  on the first item; covered members consume no extra tokens and denied groups drop all remaining
  items for the 15 s reservation TTL. Over-limit updates are dropped after allowlist/private
  admission and duplicate `update_id` check and before inbox/parse/backend/actions; at most one
  static content-free warning per chat per 60 s is sent best-effort for message/emergency drops.
  In-memory maps are bounded/GC'd and reset on restart; no SQLite schema change is involved.
- Configuration changes require editing the config file and a standard `ghost-linkd` service
  restart; there is no live reload. Restarting clears buckets, album reservations, and warning
  windows.

### Command-menu lifecycle (no config fields)

Issue #119 implements ADR-0007 §6 with no new TOML fields. At startup, after `deleteWebhook`,
`ghost-linkd` synchronizes a scoped `setMyCommands` menu only for positive allowlisted owner
private chats derived from `telegram.allowed_user_ids` (non-positive, duplicate, or out-of-range
IDs are ignored). The menu contains only implemented, Telegram-validated commands
(`BotCommand::default_commands()`, including `/mode` since Issue #121; the same list is used in
both pult and bridge modes); it is not set globally and strangers never receive a menu request. Synchronization is best-effort under a bounded 5 s total budget across owner chats:
failures/timeouts log only static operation/error-kind/HTTP-status fields and counts, never chat
IDs, tokens, command content, or Telegram error descriptions, and startup/`READY=1` continues.

On graceful SIGTERM/SIGINT shutdown, after poll/event loops, background tasks, watchdog/inhibitor,
and the outbox worker stop, the daemon clears the same scoped menu via `deleteMyCommands` for each
owner chat under a bounded 5 s total budget, then persists `clean_shutdown=1` and exits 0. Clear
failures/timeouts are static-logged and never block shutdown or the clean marker; repeated clear
is idempotent. Crash edge: a crash, SIGKILL, or power loss can leave the scoped menu visible until
the next daemon startup resynchronizes it or the guarded P1.7 emergency fallback script clears it;
normal startup/shutdown never advertises non-working commands. The fallback script was updated and
smoked in P1.7 (guarded, disabled/no autostart, outside this repository); see the
[P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md). Logs carry static status/counts only
(see Logging policy below).

### Pult and bridge chat modes (and `[bridge]` mirror settings)

ADR-0007 §1–§2 / Issue #121 adds per-chat `pult` (default for missing `chat_settings` rows and
new chats) and `bridge` modes with no mode-specific TOML fields or schema changes; reverse mirror
polling/label settings live in the separate optional `[bridge]` section below:

- `/mode` shows the current mode; `/mode pult` and `/mode bridge` switch it (exact lowercase
  arguments only, handler runs in both modes on the Message rate-limit stream; invalid/extra
  arguments get static usage/invalid replies). Success replies statically (`Mode: pult.` /
  `Mode: bridge.`), updates the store and `/status`, and does not switch projects/sessions or
  replay history; switching during an active run is allowed. An explicit mode change emits one
  durable outbox switch marker (§ “Session aliases and switch markers” below); a same-mode
  `/mode pult|bridge` reply emits no marker while still performing the P1.5 mirror recheck.
- Commands are parsed by the daemon in both modes (unknown/malformed slash input gets static
  replies, never a prompt). Pult keeps the existing auto-create prompt behavior (the Telegram
  prompt marker is appended in both modes per ADR-0008). In bridge mode without a bound session,
  ordinary text/media gets a static instruction to bind with `/resume <session-id>` or `/new`
  before any media download/preparation, OpenCode call, session creation, run, or queue; stale
  input still confirms through the normal Send anyway / Discard flow and then shows the same
  instruction. Bridge mode never auto-creates a session.
- With a bound session, both modes use the same daemon pipeline (allowlist, rate limits, inbox,
  stale confirmation, busy Queue/Interrupt, queue, permissions/forms, media, durable outbox) and
  every Telegram-originated prompt appends the plain-text final line
  `└─ Отправлено из Telegram` transiently at dispatch (text, image/album caption/fallback, PDF
  delimiters, voice transcript) exactly once; it is never stored in SQLite
  inbox/`prompt_text`/pending/queued/outbox rows or logged with content. Queued/busy/stale
  dispatch keeps the original stored text and appends the marker unconditionally when the
  prompt request is built (regardless of mode switches). Final answers and notices for
  Telegram-originated runs use the durable outbox in both modes.
- `/status` and `/help` show `Mode:`, current trusted `Project:`, bound `Session:` (alias plus
  safe ID when a chat/project alias exists, else ID or `none`), and the live mirror state line
  without paths: `Mirror: disabled` only when no session is bound, `Mirror: active` for any
  bound session in `pult` or `bridge`, and `Mirror: paused: session unavailable` when the bound
  session is unavailable. Full-session reverse mirroring (Issues #123/#136, ADR-0008) uses
  `[bridge]` settings and works in both modes; aliases/switch markers (P1.6, Issue #125) add no
  configuration fields. P1.5/P1.6 were deployed on the target host in P1.7 (2027-01-02, release
  from main `d1f1e43`/schema v10) and their manual smoke/pilot checks completed in the P1.7
  pilot; host deploy/cutover/fallback/reboot evidence is in the
  [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md). Issue #136 full-session mirror and
  unconditional marker are repository-side with host deployment pending an owner local-admin
  window; P1.8 security gate (including expanded mirror review) and P2.1–P2.3 remain pending.
  The scoped command menu includes `/mode`, `/alias`, `/aliases`, and `/unalias` and stays
  identical in both modes; menu lifecycle semantics are unchanged.

### Session aliases and switch markers (no new config fields)

ADR-0007 §7 / Issue #125/P1.6 adds chat-scoped session aliases and durable switch markers without
adding any TOML keys or schema changes (uses existing schema v10 `session_aliases` metadata APIs):

- Commands work in both `pult` and `bridge` modes on the Message rate-limit stream (never
  Emergency): `/alias <name>` assigns to the currently bound session; `/alias <name> <session-id>`
  validates and aliases a session in the current trusted project even when unbound; `/aliases`
  lists aliases for this chat across trusted projects as trusted project key, alias, and bounded
  short safe session ID (first 8 ASCII chars), capped at 50 with an omitted-count note; `/unalias
  <name>` removes a chat alias without changing binding. Alias syntax is exactly
  `[a-z0-9][a-z0-9_-]{0,31}` (1–32 ASCII bytes); invalid/extra/uppercase/leading-separator/
  malformed slash forms get static usage/invalid replies that never echo raw input. `/resume
  <alias|session-id>` resolves a current-chat/current-project alias first, rejects an alias that
  belongs to another project without falling back to a same-string session ID, and otherwise
  treats the argument as a session ID as before.
- Validation happens before saving and before resolving: safe session ID, OpenCode
  `get_session` success (404/error static), non-archived session, and exact
  `location.directory` equality with the current trusted project's configured directory (no
  canonicalization, no user-supplied paths). The stored `project_name` is the trusted config key,
  never a path. Validation failures, collisions, duplicate/other-project conflicts, and store
  errors return static replies without saving, changing binding, echoing raw arguments, paths, or
  titles, and without emitting a marker. Alias commands are allowed during an active run because
  they do not switch the bound session. `/sessions` shows `- <alias> (<short-id>) — <title>` for
  aliases in the current chat/project (otherwise existing full ID plus title; other-project aliases
  ignored); `/status` and `/help` show `Session: <alias> (<session-id>)` when the bound session has
  an alias in the current chat/project and preserve the existing `Session: <session-id>`/`none`
  and live mirror state otherwise.
- On successful `/project` (different trusted project only), `/resume` (including explicit
  same-session resume), `/new` and automatic pult session creation, and explicit `/mode` only when
  the mode actually differs, the daemon enqueues exactly one plain-text marker
  `─── переключено на <project> / <label> ───` through the durable outbox
  (`NewOutboxMessage::text` + wake, FIFO before the command reply). `<project>` is the trusted
  project key; `<label>` is the bound session's alias for the chat/project, else its short 8-char
  ID, else `none`. Failed/blocked/invalid/no-op commands and alias CRUD/list emit no marker.
  `/project` also calls mirror `request_recheck`; `/new`/auto-session emit once inside
  `ensure_new_session` (no double marker) before reply/prompt; `/mode` same-mode reply emits none
  while still rechecking the mirror. The marker is informational Telegram text only: never sent
  to OpenCode/model, never in prompts/captions/queued/pending/inbox, logs carry only static events
  (never marker text, project, alias, or session label), and terminal outbox cleanup scrubs the
  payload. No additional unit, model, voice, or schema changes; deployed on the target host in the
  2027-01-02 P1.7 release (`d1f1e43`/schema v10) with the alias/marker pilot checks completed.

### Reverse mirror bridge settings (`[bridge]`)

ADR-0007 §3 + ADR-0008 / Issues #123/#136 use the optional strict `[bridge]` section (`deny_unknown_fields`;
defaults apply when the section or any field is omitted). Configuration is read only at startup:
edit the file and restart `ghost-linkd`; there is no live reload.

| Field | Default | Validation |
| --- | --- | --- |
| `mirror_poll_ms` | `1000` | Integer `750..=5000` (poll interval for bound sessions in both modes); errors name only the field/range, never the raw value. |
| `max_concurrent_mirrors` | `4` | Integer `1..=32` (global cap on concurrent mirror tasks/requests across chats). |
| `instance_label` | `"GhostLink"` | 1–32 ASCII characters from `[A-Za-z0-9._-]`; rejects empty/whitespace/control/other/Unicode/long values with a static error that never echoes the raw label; never auto-detected from the hostname. Rendered HTML-escaped in the user signature `└─ Отправлено с <instance_label>.OpenCode.TUI` and assistant signature `└─ Ответ из <instance_label>.OpenCode.TUI`. |

Unknown `[bridge]` fields and wrong types fail `--check-config`/startup with sanitized errors
(`unknown field`/`invalid TOML`, no raw value). The safe loaded-config log summary records
`mirror_poll_ms`, `max_concurrent_mirrors`, and the validated `instance_label` (never secrets,
allowlist IDs, or paths); `Config::Debug` remains redacted for allowlist/project paths and includes
the safe bridge fields. Runtime behavior (ADR-0008 / Issue #136): allowlisted positive private chats with a bound
safe session are polled every `mirror_poll_ms` in **both `pult` and `bridge` modes**; unbound
chats never mirror. Selection includes new `type=user` and finalized `type=assistant` messages
(other types ignored). User text/images keep existing bounds (JPEG/PNG/WebP, at most 4 valid
images per message, each decoded ≤10 MiB, MIME+magic validated) and the user signature;
Telegram-origin user echoes are skipped. Assistant messages mirror only completed visible text
via `assistant_text()`; absent `finish` (partial/streaming) stops the cycle without advancing the
cursor and retries, finalized empty/whitespace/tool-only text is skipped and cursor advanced,
and finalized text is HTML-escaped/chunked ≤4000 UTF-16 with the assistant signature on the last
chunk only (no assistant images). Nearest-preceding-user origin dedupe skips all assistant entries
after a Telegram-originated user prompt so outbox final answers are delivered once; TUI-origin
assistant text mirrors once. Origin lookup uses bounded OpenCode message pagination (`limit` ≤200,
first page `order=asc|desc`, optional `type=user|assistant`, opaque `cursor`): at most 4 message
pages and 4 older origin-lookup pages per cycle. Cursor pages omit `order` (API rejects cursor
combined with order) and keep the same optional `type` filter as the first page; origin lookup
follows the same unfiltered cursor chain as the first message page and retains only `type=user`
nodes. Unknown origin is fail-safe skipped with a static reason and cursor advance. Cursor metadata stays per `(chat_id, session_id)` in existing schema v10
`bridge_cursors` (no migration); bootstrap picks the newest mirrorable user/assistant message
without forwarding history, session-switch resets, restart resumes. Errors back off
`1, 2, 4, 8, 15` s capped at 15 s and reset on success; unavailable/archived/deleted or
wrong-location sessions pause the chat with one static notice and resume only after a successful
`/resume`, `/new`, or `/mode` change. Delivery is direct best-effort (not the durable outbox): a
crash or ambiguous send may duplicate at-least-once or lose a message; no mirror text, caption,
bytes, base64, signature, or Telegram marker is stored in SQLite or logged. Historical P1.5/P1.7
pilot smoke was user-only/no-assistant; Issue #136 host deploy is pending an owner local-admin
window. See the [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md).

### `voice.transcription_model`

- Optional section and optional single field. Absent, omitted, or an empty string disables voice
  transcription (`None`); every voice message then receives the static refusal
  `Voice messages are not enabled.` with no download, catalog query, transcription, prompt, run,
  or retry. The default and example configuration keep it commented/disabled.
- When non-empty it must be a strict plain `provider/model` reference matching the existing
  `/model` syntax helpers: provider and model IDs use bounded ASCII alphanumerics plus `.`, `_`,
  `-` (model IDs additionally allow `/`, `:`, `@`), and the whole value rejects variants (`#`),
  whitespace/control characters, backslashes, URL/query syntax, `..`, `//`, and leading/trailing
  slashes. Unknown fields or malformed values fail `--check-config`/startup validation with a safe
  error that does not echo the raw value; the loaded-config log summary records only
  `voice_enabled=true|false`, never the model value.
- The configured model is validated at dispatch against the location-scoped catalog
  `GET /api/model?location[directory]=<trusted project>&types=chat` and must be an exact enabled
  match with `type` `chat` or `transcription` and `capabilities.input` containing `audio`.
  Missing/disabled/wrong-type/non-audio/catalog-error states get the static refusal
  `Voice transcription is not available right now.` with no download/transcription/prompt/run.
  Production configuration remains disabled/postponed and not live-verified: P0.1 on 2027-01-02
  failed its temporary voice probe (HTTP 404 then empty/transient timeout), the owner postponed
  voice, and config was reverted to pre-media without `[voice]` (`640 root:ghostlink`,
  `voice_enabled=false`). Explicit owner opt-in with an audio-capable model and a separate live
  gate are required before enabling; see [Runbook](runbook.md) and the
  [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).

### Incoming media attachment limits (images, albums, PDF, voice)

These limits are fixed safety constants, not TOML settings (changing them requires a code change
and review):

- Single attachment or media-group album: a Telegram `photo` (largest `PhotoSize` selected
  deterministically) or an image `document` with MIME `image/jpeg`, `image/png`, or `image/webp`.
  Album items share a `media_group_id` (1–128 ASCII alphanumeric/`_`/`-`) and are collected across
  adjacent polls in memory by `(chat_id, media_group_id)` with a **750 ms idle debounce** from the
  latest item and a **3 s absolute maximum** from the first item; albums flush at 10 items or
  before a same-chat non-album message, ordered by `message_id` ascending (`update_id` fallback).
  While albums are pending `getUpdates` uses a 1 s timeout. Any unsupported/non-image/non-PDF
  item, PDF or voice in a media group, malformed item, or album over 10 items gets an atomic
  static refusal; other media (non-image/non-PDF documents, stickers, video, `audio` music files,
  animation, etc.) and malformed metadata receive a polite static refusal. Albums remain
  image-only.
- Per-image maximum is 10 MiB (`MAX_IMAGE_ATTACHMENT_BYTES`); album maximum is 10 images
  (`MAX_ALBUM_IMAGES`) and 30 MiB decoded total (`MAX_ALBUM_BYTES`). Telegram-reported `file_size`
  metadata above the per-item/total limits is refused without downloading, and
  malformed/non-positive/absurd reported sizes (above 1 GiB) are treated as invalid metadata.
  Requested files are downloaded in chunks with per-item and remaining-total streaming caps, 30 s
  timeout, disabled redirects, and zero-byte rejection; all items are validated before any prompt.
- Downloaded bytes must be non-empty, within the per-image and total caps, and match JPEG
  (`FF D8 FF`), PNG signature, or WebP (`RIFF....WEBP`) magic equal to the declared MIME;
  mismatches/unknown bytes are refused before any OpenCode call.
- Captions become prompt text: a single image uses its caption or `Please analyze the attached
  image.`; an album joins non-empty item captions in order separated by a blank line, or uses
  `Please analyze the attached images.` when none has a caption. Captions never execute slash
  commands and media messages bypass free-text form routing. OpenCode receives a transient
  `files` array (maximum `MAX_PROMPT_FILES = 10`) of base64 data URLs (`data:<mime>;base64,...`):
  single image name `image.<ext>`, album names `image-1.<ext>`, `image-2.<ext>`, ... in order; no
  temporary files are written.
- PDF documents (Issue #94): only single non-album `message.document` updates with exact trimmed/
  case-normalized MIME `application/pdf` are accepted. `MAX_PDF_ATTACHMENT_BYTES = 10 MiB` decoded,
  `MAX_PDF_PAGES = 100`, `MAX_PDF_TEXT_CHARS = 100_000`, and `PDF_EXTRACT_TIMEOUT_SECS = 10` are
  fixed constants. Metadata `file_size` up to 1 GiB is accepted for pre-download refusal (>10 MiB
  is refused without downloading). At dispatch the daemon reuses the bounded `getFile`/file
  endpoint download (validated relative path, disabled redirects, 30 s timeout, zero-byte
  rejection, 10 MiB cap), requires the `%PDF-` magic prefix, then writes validated bytes to a
  unique service-private temporary file (mode `0600`, removed on every path) and runs fixed
  `pdftotext -q -enc UTF-8 -f 1 -l 101 <temp> -` with no shell, cleared environment plus minimal
  `PATH`, null stdin/stderr, and a 10 s kill+reap timeout. The `-l 101` limit is a bounded page
  probe for the first 100 pages plus one extra: poppler emits one form-feed (`\x0c`) separator
  per page including the last, so stdout is split on form feeds, the single trailing empty
  segment after the final separator is dropped, only the first 100 pages are kept/joined, and a
  detected 101st page (even empty) marks truncation. Output is stripped of control characters
  (except newline/tab), trimmed, capped at 100,000 Unicode scalar values (raw stdout read cap
  1 MiB) with a fixed truncation marker appended once when a page/character/output cap is
  reached. Empty/whitespace output,
  timeout, non-zero exit, encrypted/unreadable/corrupt input, or missing `pdftotext` produce the
  static refusal `Could not extract readable text from the PDF document. It was not sent to
  OpenCode.` with no OpenCode call/run/retry. Caption (or fallback `Please analyze the attached
  PDF document.`) plus the fixed delimiter section (`----- BEGIN EXTRACTED PDF TEXT -----` /
  `----- END EXTRACTED PDF TEXT -----`) is sent as one text-only prompt with no `files` entry.
  PDF text is transient and never stored in SQLite/logs/`Debug`. Oversized metadata/downloads,
  download failures, and invalid/mismatched magic get static refusals (`The PDF document is too
  large. The maximum size is 10 MiB.`, `Could not download the PDF document from Telegram. It was
  not sent to OpenCode.`, `The PDF document could not be verified as a valid PDF file. It was not
  sent to OpenCode.`). `poppler-utils` (`pdftotext`) is a runtime deployment dependency verified
  under service hardening (`pdftotext -v`); on the target host `pdftotext` 26.12.0 was verified
  executable/working as `ghostlink` under service hardening on 2027-01-02 (P0.1; see the
  [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md)). It is not
  installed automatically and a missing binary
  yields the static extraction refusal.
- Voice messages (Issue #95): only single non-album Telegram `message.voice` updates are accepted;
  `audio` music files and other media remain unsupported. Metadata requires a valid bounded
  `file_id`, integer duration 1–300 s (`MAX_VOICE_DURATION_SECS`), optional `mime_type` absent or
  trimmed/case-insensitive `audio/ogg`, optional positive `file_size` up to 1 GiB metadata
  (`MAX_VOICE_REPORTED_FILE_SIZE`; >10 MiB retained to refuse before download), and no filename.
  `MAX_VOICE_ATTACHMENT_BYTES = 10 MiB` and `MAX_TRANSCRIPT_CHARS = 20_000` are fixed constants.
  Download reuses the bounded relative-path/file-endpoint path (disabled redirects, 30 s timeout,
  zero-byte rejection, 10 MiB streaming cap), and bytes must start with `OggS` and contain the
  complete `OpusHead` signature within the first 64 bytes; mismatches/oversize/download failures
  get static refusals with no transcription/prompt/run/retry. Transcription requires explicit
  `[voice] transcription_model`; the single-attempt experimental
  `POST /api/experimental/generate/transcription` request body is
  `{model:{providerID,id},audio:{data:<base64>,mime:"audio/ogg",name:"voice.ogg"}}` with a bounded
  60 s timeout and no retry. The adapter validates the model ref and Ogg/Opus bytes locally,
  redacts `Debug`/errors (password, base URL, model IDs, base64, data URI, `voice.ogg`, URI tokens),
  and never logs the request body or transcript. Responses `{data:{text,...}}` tolerate extra
  fields; text is trimmed, must be non-empty and ≤20,000 characters, and otherwise gets the static
  refusal `Could not transcribe the voice message. It was not sent to OpenCode.` Valid transcript
  is transient prompt text as-is with no prompt `files`, never stored in SQLite/logs/`Debug`, and
  never executes slash commands/forms even if it starts with `/`. Stale confirmations show the
  placeholder `(voice message)` (or caption) plus `audio/ogg`, duration, and size metadata without
  `file_id`/filename, with document-before-buttons for long content; Discard/expiry never
  download/transcribe, Send anyway transcribes once. Busy Queue/Interrupt/queued paths store only
  metadata (no transcript) and transcribe once at dispatch; failures mark runs failed with static
  notices and no requeue/retry. Static voice refusals include `Voice messages are not enabled.`,
  `Voice transcription is not available right now.`, `The voice message is too large. The maximum
  size is 10 MiB.`, `Could not download the voice message from Telegram. It was not sent to
  OpenCode.`, `The voice message could not be verified as a valid Ogg/Opus audio file. It was not
  sent to OpenCode.`, and `Could not transcribe the voice message. It was not sent to OpenCode.`
- Only safe attachment metadata lists are persisted in SQLite (`attachment_json` columns introduced in schema v9 and preserved unchanged in schema v10; v2 list
  with `version:2` and `attachments` array, kinds `image`, `pdf`, and `voice`, backward-compatible
  with legacy single-image object decoding; no SQL migration): `kind`, `file_id`, MIME, optional
  size, optional sanitized filename (absent for voice), and optional `duration_secs` (required for
  voice, rejected on image/PDF). Bytes/base64/extracted text/transcripts, logs, and `Debug` never
  contain file IDs, filenames, captions, payloads, or tokens beyond existing prompt text fields.
- Current scope limits: JPEG/PNG/WebP images and image-only albums up to 10 images / 30 MiB total,
  plus single PDF documents up to 10 MiB / first 100 pages / 100,000 extracted chars and opt-in
  single voice messages up to 10 MiB / 1–300 s / 20,000 transcript chars; no `audio` music files,
  PDF or voice in albums, raw PDF/audio pass-through, OCR, local STT, or other document types.
  GhostLink bot reports remain text/emoji only; the only bounded outbound bot images are reverse
  TUI→Telegram mirror images in bridge mode (P1.5, `[bridge]` above, deployed in P1.7 on
  2027-01-02). The owner's local TUI bridge outside this repository is inactive+disabled as a
  guarded emergency-only fallback after cutover; daemon bridge mode mirrors bounded user
  text/images from the bound session with the configured label. Voice production config remains
  disabled until live verification.

## Laptop/systemd operations

Phase 4.4 adds no new TOML configuration fields. Laptop lifecycle behavior is driven by the systemd
unit template (`deploy/systemd/ghost-linkd.service`: `Type=notify`, `NotifyAccess=main`,
`WatchdogSec=60`, `TimeoutStartSec=30`, `TimeoutStopSec=20`, `Restart=on-failure`, `RestartSec=5`)
and standard systemd-provided environment variables read only by the daemon runtime:

- `NOTIFY_SOCKET` — filesystem path or Linux abstract `@name` for `READY=1`, `STOPPING=1`, and
  `WATCHDOG=1` datagrams. Missing/empty means notify is a no-op (local development/tests); invalid
  or unreachable values log a static warning once and never fail the daemon.
- `WATCHDOG_USEC` / `WATCHDOG_PID` — positive microsecond timeout and optional target PID. The
  daemon pings every `WATCHDOG_USEC/3`, clamped to 1 second–1 hour (20 seconds for `WatchdogSec=60`);
  absent, zero, malformed, or PID-mismatched values disable watchdog pings.
- SIGTERM/SIGINT triggers graceful shutdown (cancels loops, stops background tasks and the sleep
  inhibitor, persists pending outbox rows, clears the scoped command menu best-effort with a
  bounded total timeout, sets `runtime_state.clean_shutdown=1`, exits 0).
  SIGKILL/crash leaves the marker `0`; the next successful startup resynchronizes the scoped menu
  and enqueues one deduplicated content-free outbox notice per allowlisted private chat.
- While `store.active_runs()` is non-empty, the daemon attempts a best-effort
  `systemd-inhibit --what=sleep --who=GhostLink --why=Active OpenCode run --mode=block cat` lock. It
  may be denied by polkit under the hardened service user; denial/failure is logged with a static
  warning and never blocks runs. The accepted policy is to keep the honest denial observed live
  (`exit_code=Some(1)`, no sleep lock, runs unaffected, hardening unchanged) and not add a broad
  polkit exception; any future narrow polkit exception would require security review and live
  verification. Verify manually on the target host before relying on it.
- `runtime_state` (schema v8) adds only numeric `clean_shutdown` and `last_started_at` keys;
  schema v9 adds only nullable `attachment_json` metadata columns on `inbox`, `pending_actions`,
  and `queued_prompts` (stepwise v8→v9 migration preserves all rows; no bytes/base64). Issues #93
  albums, #94 PDF documents, and #95 voice messages reuse the same schema v9 columns with a v2
  metadata list and legacy object decoding; no SQL migration was required for them. Schema v10
  (Issue #109) adds only metadata-only `chat_settings`/`session_aliases`/`bridge_cursors` tables
  with the verified pre-v10 backup, transactional migration, and post-migration checks described
  above; no new TOML configuration fields are added by that schema step. Issue #95 adds only
  the optional `[voice] transcription_model` configuration (disabled by default), and Issue #117
  adds the optional `[rate_limits]` section (enabled by default; capacities 1–1000, refills
  1–10,000/min; config file + service restart only, no live reload). PDF support
  requires `poppler-utils` (`pdftotext`) on the runtime host verified under service hardening;
  voice requires an explicit audio-capable model and live verification of the experimental
  transcription endpoint. On 2027-01-02 P0.1 deployed release `f5d64a4`/schema v9 and
  live-verified albums and single PDF documents (with `pdftotext` 26.12.0 verified as `ghostlink`);
  voice remains disabled/postponed and not live-verified (config without `[voice]`) and requires
  explicit opt-in plus a separate live gate before enabling. Later on 2027-01-02 P1.7 deployed
  main `d1f1e43`/schema v10 with P1.1–P1.6 and completed cutover/fallback/reboot checks; see the
  [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md) and the
  [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).

`opencode.service` remains `Type=simple` with `Restart=on-failure`/`RestartSec=5` and no
`WatchdogSec` because OpenCode 2.7.0 does not implement `sd_notify`. The repository template
`deploy/systemd/opencode.service` sets `SuccessExitStatus=143` (Issue #80) so a requested
`systemctl stop opencode.service` is clean (`inactive`/`Result=success`) instead of failed until
`reset-failed`. The target host's installed unit was updated and verified on 2026-12-31
(Issue #82; root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`):
`systemd-analyze verify` passed, stop yielded `inactive`/`Result=success`/`ExecMainStatus=143`
without `failed`/`reset-failed`, start returned `active`/`Result=success` and remained `enabled`,
and unauthenticated `http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact).
`ghost-linkd.service` uses
`ProtectHome=read-only` instead of `ProtectHome=true`: trusted project paths under `/home` need
read-only traversal for startup config validation (under `ProtectHome=true`, `/home` becomes an
inaccessible tmpfs and validation fails with `project <name> path must be an existing directory`;
bind mounts do not help). `/home` remains non-writable, and OS permissions/ACLs still protect the
owner home, SSH files, and non-trusted files (`ghostlink` has only traversal `x` on shared project
parents/project directories, no read on contents); all other hardening lines are unchanged and no
bind lines are used.

Repository schema is v10 (store code, tests, and health-check default 10; Issue #109), and
ADR-0007 P1.2–P1.6 (rate limits/I15, menu lifecycle, pult/bridge modes, reverse mirror,
aliases/switch markers) are implemented and deployed on the target host; Issue #136 /
ADR-0008 expands the mirror to full-session user/assistant mirroring in both modes and
unconditional Telegram-origin marker (repository-side, host deploy pending owner local-admin
window) without new config or schema changes. The target host now runs
the 2027-01-02 P1.7 release `ghost-linkd` built from main `d1f1e43` with SQLite schema v10
(migrated from v9 with verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`;
root-only backups `/var/backups/ghostlink-4/` `pre-p17-20270102-1600`),
`ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active on loopback
`4096`, owner local bridge inactive+disabled, legacy user-local OpenCode port `49374`
stopped/decommissioned, and owner TUI wrapper routed to `4096` (see the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md)). Earlier on
2026-12-31 the target host ran release built from main `4b5f4a1` with schema v9, migrated in
place from schema v8 preserving all rows (root-only backups
`/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
`/var/backups/ghostlink-4/ghost-link.db.pre-v9`); startup logs were clean and `--check-config`
passed as `ghostlink`. Earlier on 2026-12-31 the production configuration was
applied: `/etc/opencode/opencode.json` uses the built-in OpenCode Go provider model
`opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule permission
baseline unchanged; the provider OAuth credential was imported into the agent-owned OpenCode data
store; 8 trusted projects (7 from the owner's projects root plus the existing test project) are
configured with traversal/recursive/default ACLs and scoped git `safe.directory` entries; and
enablement at that time was hybrid (historical; superseded by the P1.7 cutover on 2027-01-02:
`opencode.service` enabled+active, `ghost-linkd.service` enabled+active sole poller, owner local
bridge inactive+disabled) — `opencode.service` is enabled at boot and active, while
`ghost-linkd.service` remained disabled and inactive for manual starts with the local Telegram
TUI bridge active and owning the bot by default. The 2026-12-31 Gate G4 live checks passed
(interactive owner-driven Telegram smoke, laptop sleep/wake recovery, and live `systemd-inhibit`
probe with an honest denial under the hardened service user: no sleep lock held, hardening
unchanged at that time). The 2026-12-31 final production validation later deployed release
`ghost-linkd` from main `53d9304` (historical; SHA256
`9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; backup
`/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`), synced the installed unit to
`ProtectHome=read-only` (backup
`/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`), and completed the real-provider
validation (`/variant`, a synthetic `GHOSTLINK_REAL_OK` prompt, and a permission Once flow for
`printf 'ghostlink-real-permission-ok\n'` with outbox final delivery; `systemd-inhibit` still
honestly denied, no sleep lock). Issue #80 updated the `opencode.service` template with
`SuccessExitStatus=143`, and the target-host installed unit was updated and verified on
2026-12-31 (Issue #82; root-only backup
`/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze verify`, stop
`inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`, start
`active`/`Result=success` and `enabled`, health HTTP 401), closing the Issue #80 follow-ups. The
`systemd-inhibit` honest-denial policy is accepted (no broad polkit exception; unit hardening
unchanged). Issue #33 incoming image attachments then completed and were live-verified on
2026-12-31: the owner's local TUI bridge (updated outside this repository) forwards images in both
directions, and the GhostLink bot with the real OpenCode Go provider passed a real JPEG photo
prompt (downloaded/validated, answered through the durable outbox) and a real `shell` permission
Once flow; SQLite keeps metadata only and logs contain no base64/data URLs. On 2027-01-02 P0.1
deployed release `ghost-linkd` built from main `f5d64a4` (albums, PDF, opt-in voice; SHA256
`cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`; root-only backups
`/var/backups/ghostlink-4/ghost-linkd.pre-f5d64a4`,
`/var/backups/ghostlink-4/ghost-link.toml.pre-media`, and
`/var/backups/ghostlink-4/ghost-link.db.pre-media`): synthetic live verification passed for a
two-image album and a 622-byte synthetic PDF (47 extracted characters), both delivered through
the durable outbox; `pdftotext` 26.12.0 was verified executable/working as `ghostlink` under
service hardening; schema stayed v9 with no migration and no hardening/permission-baseline
changes (10-rule baseline, no `--auto`; production model remains
`opencode-go/deepseek-v4.1-flash`). Voice was not live-verified: the temporary probe failed (HTTP
404 then empty/transient timeout), the owner postponed voice, and config was reverted to the
pre-media state without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`); voice remains
disabled by default and requires explicit opt-in plus a separate live gate before enabling.
At that P0.1 stage the final state was `opencode.service` enabled+active,
`ghost-linkd.service` disabled+inactive (hybrid manual), local bridge active, schema v9 (all
historical). Later on 2027-01-02 P1.7 deployed main `d1f1e43`/schema v10, completed P1.5/P1.6
pilot smoke, cut over to sole `ghost-linkd`, retired legacy port `49374`, disabled the owner
bridge, routed owner TUI to `4096`, and passed fallback/reboot checks; P1.8 security gate and
P2.1–P2.3 remain pending. `audio` music/other documents, raw PDF pass-through, local STT, and
outbound bot media beyond bounded P1.5 reverse-mirror images remain unsupported (bounded reverse
mirror is deployed in P1.7); bot reports remain text/emoji only. Optional Phase 5 Cloudflare
heartbeat remains optional and not implemented. No full production-readiness claim. A newly
configured project path can return 0 models from `/api/model` until the first session/provider
warm-up; see the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md), the
[production configuration report](isolation/2026-12-31-production-configuration.md), the
[final production validation report](isolation/2026-12-31-production-validation.md), the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md), the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md), the
[Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md), the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md), and the
[operator runbook](runbook.md).

### Read-only health check

`scripts/health-check.py` is an optional stdlib-only operational helper and adds no TOML fields or
runtime behavior. It supports `--mode hybrid` (default; pre-cutover/rollback: opencode
active+enabled, `ghost-linkd` disabled/manual, user bridge active, hybrid single-poller rules) and
`--mode cutover` (current host, post-cutover/reboot: opencode and `ghost-linkd` active+enabled,
user bridge inactive+disabled, `ghost-linkd` sole poller; unavailable user bus SKIPs safely). Both
modes check unauthenticated
OpenCode loopback `/api/info` (HTTP 401 JSON object) and optional `--db` read-only SQLite checks
(`mode=ro`, schema version default 10 with `--expected-schema 9` rollback/transition, `PRAGMA
quick_check`, `clean_shutdown` consistency, aggregate counts, and metadata pattern scan). Exit
codes are `0` for no failures (warnings allowed), `1` for failures, and `2` for usage/invalid
arguments including non-loopback `--base-url` and invalid `--mode`; output is static/aggregate and
never includes secrets, IDs, row content, paths, or raw exception text. On 2027-01-02 after the
P1.7 reboot, owner `--mode cutover --skip-db` passed all 5 checks and privileged `--mode cutover
--skip-bridge --db` passed all DB/service checks (schema 10, v10 tables, quick_check ok,
clean_shutdown consistent, active runs 0, outbox pending/sending 0, metadata rows 7 /
base64-data-URL 0); see the
[P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md), the
[operator runbook](runbook.md#read-only-hybrid-health-check), and the
[2026-12-31 host verification report](isolation/2026-12-31-hybrid-health-check.md).

## Logging policy

`ghost-linkd` initializes structured logging with `tracing` writing to `stderr` with ANSI escapes
disabled for production and journal friendliness. The filter comes from `RUST_LOG` when it is valid;
otherwise it defaults to `info`. Debug verbosity is opt-in through `RUST_LOG`.

- Production logs record identifiers, statuses, counts, and validated connection metadata only.
- The startup summary logs the number of allowed users, the number of configured projects, the
  backend host and port, the timeout values, and the rate-limit enabled flag plus numeric limits
  (never unknown keys or raw invalid values). It does **not** log allowlist IDs, project names or
  paths, full URLs, config file contents, or credentials.
- Logs must never contain message text, prompts, callback keys/data, tool output, tokens, passwords,
  authorization headers, or raw update payloads. Debug logging does not relax these rules.
- Command-menu lifecycle logs carry only static operation names, counts, error kinds, and numeric
  Telegram API statuses. Menu failures/timeouts never log chat IDs, command content/descriptions,
  tokens, or raw Telegram error descriptions; the startup summary keeps static counts and
  `Telegram bot commands registered`.
- Use `ghost_link_core::Redacted<T>` for secret values. Its `Debug` and `Display` implementations
  always render `[REDACTED]`; access the inner value only explicitly with `expose_secret()`. It does
  not implement `Serialize`.

## Secrets

This configuration file holds no secrets. The Telegram bot token and OpenCode password are delivered
through the environment for local development or systemd `LoadCredential=` in production; the
OpenCode Go provider OAuth credential is stored separately in the agent-owned OpenCode data store
(not in TOML or `/etc/opencode/opencode.json`); see [Secrets](secrets.md). The daemon runtime loads
the Telegram token from `$CREDENTIALS_DIRECTORY/telegram_bot_token` when `CREDENTIALS_DIRECTORY` is
set (falling back to `TELEGRAM_BOT_TOKEN` for local development) and the OpenCode password from
`$CREDENTIALS_DIRECTORY/opencode_password` (falling back to `OPENCODE_PASSWORD`); missing or invalid
credentials stop startup cleanly. The configuration loader itself only reads the non-secret TOML
file.
