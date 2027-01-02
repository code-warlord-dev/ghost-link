# Changelog

All notable changes to GhostLink are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Full-session TUI/GUI↔Telegram mirror in both `pult` and `bridge` modes and unconditional
  Telegram-origin prompt marker (2027-01-02, Issue #136, ADR-0008): mirroring is active whenever
  an allowlisted private chat has a bound trusted OpenCode session in either mode
  (`Mirror: disabled` only when unbound; paused/resume semantics unchanged). Selection includes
  `type=user` and finalized `type=assistant` messages (other types ignored); fresh bootstrap picks
  the newest mirrorable user/assistant message without forwarding history; existing schema v10
  `bridge_cursors` metadata and `[bridge]` config stay unchanged with no migration/new field.
  User text/images keep the existing bounded validation/escaping/chunking and italic
  `└─ Отправлено с <instance_label>.OpenCode.TUI` signature plus echo suppression. Assistant
  messages mirror only completed visible text via `SessionMessage::assistant_text()` (text parts
  only; reasoning/tools/non-text/non-image ignored): absent `finish` (partial/streaming) stops the
  cycle without mirroring or advancing the cursor so finalization retries once; finalized
  empty/whitespace/tool-only steps are skipped with static reasons and cursor advance; finalized
  text is HTML-escaped/chunked ≤4000 UTF-16 with distinct italic
  `└─ Ответ из <instance_label>.OpenCode.TUI` last-chunk signature. Nearest-preceding-user origin
  dedupe skips all assistant entries after Telegram-originated prompts (daemon prompt ID,
  bridge marker, legacy IDs/prefix) with static reasons/cursor advance so durable outbox final
  answers are delivered once, while TUI-origin finalized assistant text mirrors once even across
  tool-call steps. Origin lookup uses bounded OpenCode `GET /api/session/{id}/message` pagination
  (`limit` ≤200, first page `order=asc|desc`, optional `type=user|assistant`, opaque `cursor`;
  cursor pages omit `order` as required by OpenCode and keep the same optional `type` filter;
  max 4 message pages + 4 older origin-lookup pages on the same unfiltered cursor chain with
  only `type=user` nodes retained per cycle), with owner-safe unknown-origin skip instead of
  duplicate answers. Follow-up contract fix: cursor+order is rejected by the live API, so
  `session_messages_page` omits `order` when `cursor` is present and origin lookup follows the
  same unfiltered cursor chain (also updating mock enforcement/tests and docs). Added OpenCode paginated message-page client types/query
  support and contract tests, mirror unit/loopback mock tests (pult active, unbound disabled,
  paused/resume, assistant finalized/chunking/signatures, partial wait, empty/tool-only,
  ordering, Telegram-origin tool-chain dedupe, paginated origin/bound, unknown-origin, leaks),
  daemon composition tests for both modes, and updated dialogue/poller/outbox marker tests for
  both modes plus image/album/PDF/voice/queued paths. Every Telegram-originated prompt reaching
  OpenCode now carries the plain-text final line `└─ Отправлено из Telegram` appended exactly once
  in both `pult` and `bridge` modes (transient in prompt/model context only — never persisted in
  SQLite/logs/`Debug`/outbox). Added `docs/adr/0008-full-session-telegram-mirror.md` (Accepted),
  ADR index next number 0009, and minimal ADR-0007 amendments; updated architecture §5.17/§5.18,
  configuration, runbook manual mirror checks/limits, security additional limits/threat table
  (I1–I15 preserved, no new invariant), README, roadmap, backlog, isolation, STATE/NEXT, and
  help/status expectations. No changes to schema, config fields, single-poller, allowlist/private
  admission, active-run/no-replay/`--auto`/model/voice/hardening; host deploy pending owner
  local-admin window and P1.8 must include expanded mirror security review.

- P1.7 host cutover, fallback, and reboot operational report (2027-01-02): added sanitized
  docs-only report `docs/isolation/2027-01-02-p17-cutover-reboot.md` recording the target-host
  deploy of the release built from main `d1f1e43` (binary SHA256
  `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`), SQLite migration v9→v10
  with verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak` and root-only
  backups under `/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`), successful `--check-config`
  as `ghostlink`, and the P1.5/P1.6 manual smoke completed in the P1.7 pilot (default `pult`,
  `/new`, aliases, `/resume`, `/mode`, synthetic `PILOT_OK` delivery through the durable outbox,
  bounded reverse mirror with signature and no echo/assistant mirror, switch markers, schema 10
  and legacy attachment decode checks, attachment metadata rows 7 / base64-data-URL patterns 0,
  active runs 0, outbox pending/sending 0). Records final state (`ghost-linkd.service`
  enabled+active sole poller, `opencode.service` enabled+active on loopback `127.0.0.1:4096`,
  owner local bridge inactive+disabled, legacy user-local OpenCode port `49374`
  stopped/decommissioned, owner TUI session migrated to the system server and `/resume` bound to
  the same session, owner wrapper routing to `4096` completed with 28 mock routing checks —
  operational issue #133), fallback safeguards/smoke (issue #132: updated per ADR-0007 §8 with
  backup outside repo, 16 loopback mock tests, active-daemon refusal exit 3 with daemon state
  unchanged, inactive path lock/menu-clear/static warning/start, clean stop/restart with 16
  commands and no crash notice; best-effort lock-check caveat and fallback script legacy-target
  config follow-up), reboot smoke (owner `--mode cutover --skip-db` 5/5 PASS and privileged
  `--mode cutover --skip-bridge --db` all PASS; first boot start at 16:45:05 failed before
  network ready and systemd restarted 5 s later with `NRestarts=1`, second start clean with
  `restart_notices=0`, no crash notice, no WARN/ERROR/leaks, poll batches `rejected=0`/
  `rate_limited=0`), and rollback readiness (verified schema-9 pre-v10 backup read-only,
  procedure and `--expected-schema 9` documented/tested; destructive rollback rehearsal not
  executed in production). Updated current-state documentation in `README.md`, `docs/runbook.md`,
  `docs/architecture.md`, `docs/configuration.md`, `docs/security.md`, `docs/isolation.md`,
  `docs/roadmap.md`, `docs/README.md`, `docs/adr/0007-single-poller-and-bridge-absorption.md`,
  `docs/backlog.md`, `Мост_и_ghost-linkd.md`, `STATE.md`, `NEXT.md`, and this changelog. Note
  P1.8 security gate remains pending and P2.1–P2.3 remain pending; no model change
  (`opencode-go/deepseek-v4.1-flash`), no `--auto`, 10-rule OpenCode baseline and hardening
  unchanged, voice disabled/postponed with no `[voice]`, no full production-readiness claim.
  Docs-only report/status PR; no code/config/unit/script/test changes.

- Multi-backend agent support added to future backlog (2027-01-02, Issue #129): added Section 16
  "Multi-backend agent support (`AgentBackend` port + adapters)" to `docs/backlog.md` with
  explicit Backlog / not implemented / not accepted scope / not scheduled status and planning
  reference [Issue #129](https://github.com/code-warlord-dev/ghost-link/issues/129). Records the
  different agent world models (OpenCode, Codex/Claude Code, Aider, Cursor-like), `ghost-linkd`
  core/port/adapter architecture, `AgentBackend` operations (identity/capabilities, trusted
  projects/workspaces, sessions, prompt/interrupt/run status, `EventStream` subscription, optional
  models returning `NotSupported`, permissions/forms), opaque refs (`ProjectRef`, `SessionRef`,
  `RunRef`, `PermissionRef`; core never parses `opaque`), normalized types (`ProjectInfo`,
  `SessionInfo`, `ModelInfo`, `ModelRef`, `RunStatus`, `PromptInput`/`MessageOrigin`, `AgentEvent`/
  `PermissionOption`, `BackendCapabilities`, `EventStream`), state/storage implications
  (`chat_state` backend/project/session/mode, `(backend_id, project_name, alias)` aliases,
  `(chat_id, session_ref)` mirror cursors, backend-switch reset, verified backup/rollback
  migration), configuration direction (`[backends.<id>]` with systemd-managed credentials,
  trusted `[[workspaces]]`/roots and no arbitrary user paths), hard parts/open questions (event
  normalization, fail-closed permissions without `--auto`, honest bridge-mirror capabilities,
  session identity, filesystem validation, no persisted model values/model switches only with
  owner approval, per-backend isolation), rollout order (finish ADR-0007 first, OpenCode behind
  the port with zero behavior change, accept separate "Multi-backend support" ADR, then a second
  backend such as Codex/Claude Code, later Aider/others), and guardrails (I1–I15, local-admin-only
  credentials, no hardening relaxation, static safe errors/logs, no implementation before an
  accepted ADR). Minimally updated prerequisites/additional reuse notes to state that
  multi-backend work depends on the completed ADR-0007 cutover/security gate and its own ADR, is
  future architecture outside current P1.7/P1.8 and Priority 0 interactive command input UX, and
  must account for adapter/alias/mirror reuse in the future ADR. Updated `STATE.md` and `NEXT.md`
  links/status for merged PR #130/main `f38e79f` and this Issue #129 PR. Docs-only: no
  code/config/schema/ADR acceptance/host changes; multi-backend remains backlog only with no
  implementation or ADR now, and existing priorities are unchanged.

- Cutover health-check mode and P1.7 runbook readiness (2027-01-02, Issue #128): added explicit
  `--mode {hybrid,cutover}` to `scripts/health-check.py` with `hybrid` as the unchanged default
  (existing check names/statuses/details/JSON and all existing tests preserved). Cutover mode adds
  `ghost_linkd_service` required active+enabled, `bridge_service` requiring the user
  `ghostlink-telegram-bridge.service` inactive+disabled (active/enabled FAIL with static details;
  unavailable user bus SKIPs without crashing), and `single_poller` PASS only for active
  `ghost-linkd` with inactive bridge (`ghost-linkd.service active; bridge inactive (sole poller)`),
  FAIL for both active (token polling conflict), WARN for fallback bridge active/daemon inactive or
  neither active, and SKIP when bridge state is unavailable/skipped; `--skip-systemd` SKIPs all
  service/topology checks and `--skip-bridge` SKIPs bridge/single-poller checks while
  `opencode_health` and optional read-only DB checks remain unchanged (default expected schema 10,
  `--expected-schema 9` still supported, `clean_shutdown` compares daemon active state). Help,
  epilog, and examples updated; argparse rejects invalid modes with exit 2; output remains
  static/sanitized stdlib-only with stable JSON shape (`{ok, failures, warnings, checks}`). Added
  13 cutover tests in `tests/test_health_check.py` covering all-green JSON/DB, daemon inactive/
  disabled/enabled-inactive failures, bridge active/enabled/inactive combinations, both-active
  conflict, fallback/no-poller warnings, user-bus unavailable SKIP, skip flags, schema 9, help/
  invalid mode, and static/sanitized output (50 health-check tests total, all passing). Added a
  dedicated runbook section "P1.7 cutover, reboot smoke, fallback safeguards, and rollback (local
  admin console only; pending owner window)" with ordered local-admin commands/checks for
  preflight/root-only backups plus verified pre-v10 backup, staged `--check-config` as
  `ghostlink`, quiet-window bridge stop and lock/state/active-run checks, deploy/reload/verify,
  manual pilot with bridge stopped, schema 10/migration/legacy attachment/log leak checks,
  mandatory P1.5 manual mirror smoke and P1.6 alias/marker pilot checklist, cutover disable/stop
  bridge then enable/start `ghost-linkd`, post-cutover `--mode cutover` PASS with exactly one
  poller, reboot smoke/default pult/clean-marker/log checks, fallback script safeguards and
  refusal/lock-held/inactive-path/no-autostart manual smoke cases, and rollback (graceful daemon
  stop, pre-v10 backup restore owner/mode, schema 9 hybrid verification, previous binary/unit/
  config restore, guarded bridge re-enable, data-loss caveat). Updated health-check documentation
  and status notes in `docs/runbook.md`, `README.md`, `docs/configuration.md`, `docs/isolation.md`,
  `docs/roadmap.md`, and minimally `docs/adr/0007-single-poller-and-bridge-absorption.md` (P1.7
  row/status distinguishes repository readiness from pending host execution), plus `STATE.md`,
  `NEXT.md`, and this changelog. Repository readiness only: actual host deploy/schema v10
  migration/cutover/fallback script update/reboot/rollback smoke are NOT executed yet; host remains
  `f5d64a4`/schema v9/hybrid (opencode enabled+active, ghost-linkd disabled+inactive, local bridge
  active, voice disabled/postponed). No daemon/config/unit/schema/model changes, no host/systemd/
  config/DB/sudo/local-bridge mutations, no cutover, and no service enablement changes.

- P0.1 media deploy/live verification report (2027-01-02, Issue #102): added sanitized docs-only
  report `docs/isolation/2027-01-02-media-albums-pdf-live.md` for the target-host deploy of
  `ghost-linkd` built from main `f5d64a4` (media release albums/PDF/opt-in voice; later docs-only
  guide `361124c` did not alter code; SHA256
  `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`) with root-only backups
  `ghost-linkd.pre-f5d64a4`, `ghost-link.toml.pre-media`, and `ghost-link.db.pre-media`; schema
  stayed v9 with no migration, no hardening/config/unit changes (installed unit retained
  `ProtectHome=read-only`/hardening), 10-rule OpenCode permission baseline unchanged with no
  `--auto`, and production model unchanged (`opencode-go/deepseek-v4.1-flash`). Records
  `pdftotext` 26.12.0 verification as `ghostlink` under service hardening; synthetic live
  verification of a two-image album (one ordered prompt) and a 622-byte PDF (47 extracted
  characters), both delivered through the durable outbox; voice gate not completed — temporary
  probe failed (HTTP 404 then empty/transient timeout), owner postponed voice, config reverted to
  pre-media without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`), voice
  disabled/not live-verified; and cleanup/final state (`clean_shutdown=1`, active runs 0, outbox
  56 rows all done, schema v9, attachment metadata 7 with `image:3`/`pdf:2`/`voice:2`, bad
  payload/base64/data-URL counts `[0,0,0]`, journal scan 0 findings, privileged/owner read-only
  health-checks PASS, `opencode.service` enabled+active with unauth loopback health 401,
  `ghost-linkd.service` disabled+inactive, local bridge active, no host changes left beyond
  restored pre-media config). Notes host remains `f5d64a4`/schema v9 while repository main
  `c957b0c` has ADR-0007 P1.1–P1.6 code/tests pending deploy; P1.5 manual mirror smoke and P1.6
  pilot checklist pending deploy; P1.7 cutover/deploy, P1.8 security gate, P2.1–P2.3 pending;
  optional Phase 5 not implemented; bounded synthetic verification, not full production
  readiness. Updated status/links in `docs/isolation.md`, `README.md`, `docs/runbook.md`,
  `docs/configuration.md`, `docs/security.md` (I13/I14 evidence/status only, invariants
  unchanged), `docs/architecture.md` overview/status notes, `docs/roadmap.md`,
  `docs/adr/0007-single-poller-and-bridge-absorption.md` (P0.1 report done),
  `Мост_и_ghost-linkd.md` current-state sections,
  `docs/isolation/2026-12-31-image-attachments-live.md` later-update note, `STATE.md`, `NEXT.md`,
  and this changelog. Docs-only; no code/config/unit/script/host changes.

- Session aliases and durable switch markers (2027-01-02, Issue #125): implemented ADR-0007 P1.6
  in `ghost-link-core` and `ghost-linkd` without schema, model, unit, host, voice, or deploy
  changes. Core adds strict `Command::Alias(String, Option<String>)`, `Command::Aliases`, and
  `Command::Unalias(String)` with `CommandKind` variants, `as_str`/`argument`/redacted `Debug`,
  and `is_valid_alias` enforcing exactly `[a-z0-9][a-z0-9_-]{0,31}` (1–32 ASCII bytes);
  `/alias` accepts one validated alias and optional validated session-ID target (max two tokens),
  `/aliases` rejects arguments, `/unalias` requires one validated alias, `/resume` continues
  accepting alias-shaped session-ID tokens; missing/invalid/extra/uppercase/leading-separator/
  malformed slash forms return static `CommandError` replies with no raw-echo, and all new
  commands use the Message rate-limit classifier (never Emergency). Menu
  `BotCommand::default_commands()`, `HELP_REPLY`, parser/menu/rate-limit/redaction tests, and the
  README command table include `/alias`, `/aliases`, `/unalias`, and
  `/resume <alias|session-id>`. Daemon uses existing schema v10 `session_aliases` metadata APIs
  (`upsert_alias`, `resolve_alias`, `list_aliases`, `delete_alias`) with no migration: aliases are
  chat-scoped and store the trusted `project_name` config key (never a path); target sessions are
  validated before saving or resolving with safe session ID, OpenCode `get_session` success
  (404/error static), archived rejection (`Session::is_archived`), and exact
  `location.directory` equality to the current trusted project configured path (no
  canonicalization). Validation failures, collisions, duplicates, cross-project conflicts, and
  store errors return static safe replies without saving, changing binding, echoing raw arguments/
  paths/titles, or emitting markers; alias commands are allowed during an active run. `/alias
  <name>` assigns to the bound session or gives static guidance when unbound; `/alias <name>
  <session-id>` aliases a valid current-project session even when unbound; duplicate same
  alias/session is idempotent, replacing the same session's alias updates it, and cross-project/
  collision attempts fail closed static. `/aliases` lists this chat's aliases across currently
  trusted projects as trusted project key, alias, and bounded short session ID (first 8 ASCII
  chars via `short_session_id`), sorted, capped at 50 with an omitted-count note, with static
  empty/error replies and no paths/titles/content/full IDs. `/unalias <name>` deletes a chat
  alias and replies statically removed/not-found without changing binding. `/resume
  <alias|session-id>` resolves current chat/project aliases first (tested precedence over a
  same-string session ID), rejects aliases found only in another project for this chat without
  falling back to a session ID, otherwise treats the argument as a session ID and preserves all
  existing fail-closed checks (active bound run, trusted project, get_session 404/error, exact
  location, archived rejection, backend active_sessions, local active run); success sets the
  session, calls mirror `request_recheck`, enqueues one durable outbox marker, and replies with
  safe alias/ID display; failures emit no marker. `/sessions` maps current chat/project aliases to
  `- <alias> (<short-id>) — <title>` (else existing full safe ID/title) preserving current marker,
  order/limit, sanitization, and no paths while ignoring other-project aliases; `/status` and
  `/help` show `Session: <alias> (<id>)` for chat/project aliases or existing
  `Session: <id>`/`none` without paths and with unchanged live mirror state. Switch markers are
  exact plain text `─── переключено на <project> / <label> ───` (trusted project key; label =
  chat/project alias, else bounded short ID first 8 ASCII chars, else `none`) enqueued exactly
  once through durable outbox `NewOutboxMessage::text` with wake, FIFO before the command reply:
  successful `/project` to a different trusted project (session cleared → `none`, plus mirror
  `request_recheck`), successful `/resume` including explicit same-session resume, successful
  `/new` and automatic pult session creation in `ensure_new_session` (emitted once there before
  reply/prompt; `/new` does not double-emit), and explicit `/mode pult|bridge` only when the mode
  actually differs (same-mode reply emits no marker while preserving mirror recheck); failed,
  blocked, invalid, already-selected/no-op commands and alias CRUD/list emit none. Markers are
  informational Telegram text only: never sent to OpenCode/model, never in prompts/captions/
  queued/pending/inbox, logs carry only static events without marker text/project/alias/session
  labels, terminal outbox cleanup scrubs payloads, and retry/FIFO/dedupe lifecycle is unchanged.
  Added parser/menu/help/classifier tests, alias CRUD/validation/collision/cross-project/active-
  run/store-error mapping tests, `/aliases` multi-project/bounded/empty/pathless tests, `/unalias`
  and `/resume` precedence/failure/archived/marker tests, `/sessions`/`/status`/`/help` label
  tests, pure marker helper tests, event/no-op/failure/one-marker tests, automatic session/prompt
  leakage tests, durable outbox row-before-reply/FIFO/retry/scrub tests, log-redaction tests, and
  intentionally updated existing dialogue/poller/events/outbox assertions for new switch marker
  messages. Updated architecture §5.19 (plus §5.16/§5.17/§6/schema table), configuration,
  runbook (alias/marker behavior and mandatory pilot checklist; host remains `f5d64a4`/schema
  v9), security additional limits/threat row (I1–I15 preserved, no new invariant), isolation,
  roadmap, README, STATE/NEXT/CHANGELOG; ADR-0007 untouched; no schema/model/unit/host/voice/
  cutover P1.7/P1.8 changes.

- Bounded reverse TUI→Telegram mirror (2027-01-02, Issue #123): implemented ADR-0007 P1.5 in
  `ghost-linkd`/`ghost-link-tg`/`ghost-link-opencode` without schema, model, unit, voice, host,
  or deploy changes. Added optional strict `[bridge]` config (`mirror_poll_ms = 1000`, valid
  `750..=5000`; `max_concurrent_mirrors = 4`, valid `1..=32`; `instance_label = "GhostLink"`,
  valid 1–32 ASCII `[A-Za-z0-9._-]` never hostname-derived) with fail-fast validation that never
  echoes raw invalid values, safe loaded-config summary fields (`mirror_poll_ms`,
  `max_concurrent_mirrors`, safe label), redacted allowlist/paths plus safe bridge fields in
  `Config::Debug`, example config `[bridge]` block, and unit/CLI tests including side-effect-free
  `--check-config`. `ghost-link-opencode` parses tolerant user `SessionMessage.files` entries
  (`data` base64, optional `mime`/`name`/`source`, unknown fields ignored, bounded entries) via
  public `SessionFile` and tolerant top-level `archived`/`time.archived` markers with
  `Session::is_archived`; manual `Debug` redacts message text/content, error/tool payloads, file
  base64, filenames, and source metadata (archived sessions without a reported marker manifest as
  unavailable/404). `ghost-link-tg` adds `send_photo(chat_id, bytes, ImageMime, caption,
  parse_mode)` multipart `sendPhoto` with positive chat ID, non-empty ≤10 MiB bytes, caption
  ≤1024 UTF-16 code units, validated `parse_mode`, fixed safe `image.jpg`/`image.png`/`image.webp`
  filename and matching MIME, single request, and sanitized API/transport/validation errors
  without token, bytes/base64, caption, or filename; existing `send_formatted_message` remains
  the HTML text path. `ghost-linkd` adds `mirror.rs` with shared `MirrorControl` live
  status/resume hooks and bounded `MirrorWorker`: only allowlisted positive private chats in
  `bridge` mode with a bound safe session (pult never mirror-polls, idle sessions mirror); poll
  every `mirror_poll_ms`, error backoff `1, 2, 4, 8, 15` s capped at 15 s reset on success,
  global `max_concurrent_mirrors` semaphore, bounded maps/tasks, prompt cancellation and bounded
  shutdown join. Session-aware cursors use existing `bridge_cursors` metadata APIs: first enable
  (no usable cursor) and bound-session switches bootstrap to newest existing `type=user` message
  or empty marker without forwarding history (reset even if the new session has an old row);
  leaving bridge preserves the cursor, re-entering the same session/restart resumes it; messages
  sort oldest→newest, select strictly after `last_message_id` in the list else fallback
  `created > last_created`, with safe missing-timestamp/malformed handling; cursor advances only
  after delivered or permanently skipped. Mirrors only `type=user` messages; assistant/idle/
  system/synthetic/shell/skill/compaction/switching messages never mirror; echo suppression skips
  `└─ Отправлено из Telegram` markers, legacy `Отправлено из Telegram:` prefix, legacy
  `msg_tg_<update_id>` and daemon `msg_<32 lowercase hex>` prompt IDs, and own bot messages.
  Text is HTML-escaped and chunked to ≤4000 UTF-16 code units without splitting surrogates or
  entities, with the italic signature `<i>└─ Отправлено с <instance_label>.OpenCode.TUI</i>`
  appended only to the last chunk (label escaped), and whitespace-only text skipped. Inline
  user images support only JPEG/PNG/WebP with declared MIME parsing `ImageMime` and matching
  magic, base64 length bounded before decode, ≤10 MiB decoded each, at most 4 valid images per
  message, all files validated before any send; unsupported/non-inline/malformed/oversize/
  magic-mismatch/more-than-4 files are skipped with static reasons while remaining valid
  text/images still mirror, and nothing-supported messages permanently skip. Photos send in
  order via `sendPhoto`; first caption carries escaped text + newline + signature when it fits
  the 1000 UTF-16 safe caption budget, otherwise a signature-only caption with separate text
  chunks (signature last chunk); later images have no caption. Session availability requires
  successful `get_session` and exact `location.directory` equality with the trusted project path
  (no canonicalization); 404/deleted, archived, missing/mismatched location, or invalid session
  IDs pause that chat/session with `Mirror: paused: session unavailable` and one static
  content-free notice per pause event (best-effort direct, no spam, no auto-switch); transient
  5xx/network errors back off without pausing; mirroring resumes only after explicit successful
  `/resume`, `/new`, or `/mode` change via shared Dialogue hooks (failed commands do not clear
  pause; `/mode pult` stops, `/mode bridge` rechecks). Reverse delivery is direct best-effort,
  not the durable outbox: no mirror text/caption/bytes/base64/signature is stored in SQLite
  inbox/outbox/pending/queued rows or `Debug`; ambiguity/crash duplication (at-least-once) and
  loss are documented; logs contain only static kinds/reasons/counts/safe IDs/error kind/HTTP
  status. `/status` and `/help` replace the P1.4 static `MirrorState::placeholder` (not-started)
  with live
  shared `Mirror: disabled` (pult/unbound), `Mirror: active` (bound bridge), or `Mirror: paused:
  session unavailable` without paths; `HELP_REPLY` notes reverse mirroring and skipped
  assistant/Telegram-origin messages. Daemon main wires shared control into `Dialogue` and
  spawns/joins the worker with allowlisted IDs/projects/config without changing clean-shutdown
  marker, menu clearing, or outbox behavior. Added config/CLI/logging tests, OpenCode
  files/redaction/archived tests, Telegram `sendPhoto` payload/validation/redaction tests, mirror
  unit/loopback tests (cursors/bootstrap/resume/session switch/restart/fallback, echo/assistant
  skip, text chunking/escaping/signature/surrogates, image bounds/magic/captions/overflow/
  unsupported skip, backoff/transient cursor retention/pause-no-spam/resume/transient 5xx, pult
  no-poll, concurrency max=1, shutdown, no logs/DB/outbox/`Debug` content leaks), dialogue live
  state and `/resume`/`/new`/`/mode` hook tests including failed commands, and full daemon
  bridge/pult composition tests. Updated architecture §5.17–§5.18/§6/flow/table, configuration
  (`[bridge]` and live mirror state), runbook (reverse mirror behavior and mandatory pending
  P1.5 manual smoke checklist), security additional limits/threat row (I1–I15 preserved, no new
  invariant), isolation, roadmap, README, example config, STATE/NEXT. ADR-0007 untouched; target
  host remains `f5d64a4`/schema v9 with `opencode.service` enabled+active, `ghost-linkd.service`
  disabled/inactive, local TUI bridge active, voice disabled; mandatory manual mirror smoke is
  pending deploy/P1.7.

- Pult/bridge chat modes and Telegram prompt marker (2027-01-02, Issue #121): implemented ADR-0007
  P1.4 inside `ghost-linkd` before reverse mirror (later P1.5), aliases/switch markers (P1.6),
  cutover/fallback (P1.7), schema changes, or model changes. `ghost-link-core` adds strict `/mode`
  parsing (`/mode` shows current; `/mode pult`/`/mode bridge` accept only exact lowercase
  arguments; invalid/extra/uppercase/malformed slash forms become static invalid/usage replies)
  with `ModeArg` and updated help text. `BotCommand::default_commands()` adds `/mode`
  ("Show or switch pult or bridge mode"); the scoped menu helper/lifecycle is unchanged and both
  modes advertise the same working command list. Per-chat mode uses existing schema v10
  `chat_settings` APIs (`get_mode`/`set_mode`, missing rows and new chats default to `pult`);
  `/mode` is handled in both modes on the Message rate-limit stream (never Emergency), replies
  statically (`Mode: pult.`/`Mode: bridge.`), does not switch projects/sessions or replay history,
  is allowed during an active run, and emits no switch marker yet. Commands are parsed and handled
  by the daemon in both modes; unknown/malformed slash commands get static replies and are never
  forwarded as prompts; captions/attachments still never execute commands/forms. `pult` mode
  preserves existing behavior/tests (auto-create session when none, no Telegram prompt marker).
  In `bridge` mode without a bound session, ordinary non-command text/media gets a static
  instruction to use `/resume` or `/new` before metadata refusal, media download/preparation,
  OpenCode calls, session creation, runs, or queueing; stale messages still follow the normal
  Send anyway / Discard confirmation and confirming without a bound session yields the same static
  instruction after the one-time action is consumed with no prompt/run. With a bound session,
  bridge input uses the existing daemon pipeline (allowlist, rate limits, inbox, stale, busy
  Queue/Interrupt, queued dispatch, one active run per session, permissions/forms, media limits,
  durable outbox) targeting the exact trusted session and never auto-creates a session. Every
  Telegram-originated bridge prompt gets the plain-text final line `└─ Отправлено из Telegram`
  appended transiently at request build/dispatch exactly once: text `text\nmarker`;
  image/album caption/fallback + marker; PDF caption/fallback + delimiters/extracted text +
  marker at end; voice transcript + marker at end; pult prompts get no marker. Marker is never
  persisted in SQLite inbox/`prompt_text`/pending/queued rows, never logged with content, and
  never executes commands/forms; queued/busy/stale dispatch computes the marker from the current
  chat mode at dispatch (stored prompt text remains original) and tests cover both switch
  directions. Final answers, run notices, static replies, permissions, forms, busy UI, stale
  confirmation, and outbox semantics match pult mode (durable outbox final answers for
  Telegram-originated runs as the explicit UX improvement over the old local bridge).
  `/status` and `/help` show `Mode:`, trusted `Project:`, bound `Session:` (or `none`), and a
  mirror state line without paths; at that P1.4 stage structured `MirrorState::placeholder`
  reported static disabled (pult/unbound) or not-started (bound bridge session) lines, later
  replaced by live P1.5 states above. `/status` keeps model/
  active-run/pending lines unchanged. Added core parser tests, tg menu/parser parity tests,
  daemon dialogue/loopback tests (bridge no-session text/media and stale confirm without download/
  backend/session/run, pult regressions, marker exact-final-line/once/no-DB-or-log-leak for text/
  image/album/PDF/voice with no files for PDF/voice, commands/unknown slash/caption handling in
  bridge, busy/queue/interrupt, stale Send/Discard, permissions/forms/outbox, mode switching +
  status/help + active-run, mode-at-dispatch both directions, `/status`/`/help`/mirror helper,
  menu includes `/mode`), and poller/rate-limit integration tests (original inbox text without
  marker, no-session media no-download guidance, `/mode` Message-stream bucket in both modes,
  no content/bytes/secret leaks). Updated architecture §5.16/§5.17, security additional limits/
  threat notes (I1–I15 preserved, no new invariant/schema, marker plain text, exact bound trusted
  session), configuration/runbook (`/mode` usage, default pult, bridge no-session guidance,
  outbox final answers; reverse mirror not yet implemented at that P1.4 stage and added in the
  P1.5 entry above), isolation, roadmap, README,
  STATE/NEXT. Main includes P1.3 command-menu lifecycle merged in `60c92a1` (Issue #119/PR #120);
  target host remains `f5d64a4`/schema v9 with no host/deploy/config/unit/model changes. ADR-0007
  untouched.

- Scoped Telegram command-menu lifecycle (2027-01-02, Issue #119): implemented ADR-0007 P1.3 in
  `ghost-link-tg` and `ghost-linkd`. Added `TelegramClient::set_my_commands_for_chat` sending
  `setMyCommands` with `{commands:[...], scope:{type:"chat", chat_id:<positive>}}` and
  `delete_my_commands_for_chat` sending `deleteMyCommands` with `{scope:{type:"chat", chat_id}}`,
  both validating positive chat IDs and Telegram command limits before any network request (command
  names 1–32 lowercase ASCII letters/digits/underscores, descriptions 1–256 non-whitespace
  non-control characters, at most 100 commands, empty arrays allowed) and reusing existing JSON
  timeouts/token-scrubbed errors; the unscoped `set_my_commands` remains for compatibility without
  daemon usage. `BotCommand::default_commands()` contains only implemented commands
  (`start`, `help`, `projects`, `project`, `new`, `sessions`, `resume`, `models`, `model`,
  `variant`, `status`, `cancel`; `/stop` alias unchanged) and all entries validate. Added
  `ghost-linkd::menu` helpers (`sync_command_menu`/`clear_command_menu`) that normalize positive
  unique owner chat IDs (from allowlisted `allowed_user_ids`, skipping non-positive/duplicate/
  out-of-range IDs), run sequential scoped requests under one bounded 5 s total timeout per
  operation, and return counts-only reports. Startup syncs the scoped menu after `deleteWebhook`
  and before lifecycle markers/`READY=1`; failures/timeouts log static operation/error-kind/numeric
  API status/count fields only (no chat IDs, tokens, command content, or raw error descriptions)
  and never fail startup or prevent `READY=1`; the existing `Telegram bot commands registered` log
  now carries static counts. Graceful SIGTERM/SIGINT shutdown stops poll/event loops, background
  tasks, inhibitor/watchdog, and the outbox worker as before, then clears the same scoped menu
  under the bounded 5 s total budget, then persists `clean_shutdown=1` and exits 0; delete
  failures/timeouts are static-logged, never fail shutdown, and repeated clear is idempotent. A
  crash/SIGKILL can leave the scoped menu until the next daemon start or P1.7 fallback clear
  (documented best-effort crash edge). Added Telegram client tests (exact scoped request paths/bodies,
  multiple/empty command arrays, positive chat ID and command/limit validation before network, API
  and network token-redaction, default command parser parity), menu helper tests (scoped/positive
  filtering, idempotency, failure/timeout bounded static logs without IDs/tokens/descriptions), and
  full daemon composition tests with mock Telegram/OpenCode (startup scoped menu only for
  allowlisted owners, no pre-shutdown delete, startup failure/timeout still reaches ready,
  graceful delete success/failure/timeout still writes `clean_shutdown=1` and exits promptly
  without leaks). Updated architecture §5.16/failure semantics, security throttling/logging notes
  and threat row, configuration/runbook command-menu lifecycle and crash-edge guidance, isolation,
  README, STATE/NEXT. No bridge/mode/aliases/mirror/cutover, model, host, deploy, config, unit, or
  schema changes; ADR-0007 untouched. Main includes P1.2 ingress rate limits merged in `7643024`
  (Issue #117/PR #118) and P1.1 schema v10 merged in `51a4884` (Issue #109/PR #112); target host
  remains `f5d64a4`/schema v9.

- Ingress rate limits and invariant I15 (2027-01-02, Issue #117): implemented ADR-0007 P1.2 in
  `ghost-linkd` with optional strict `[rate_limits]` configuration (`enabled = true`, message
  capacity 20 / refill 30 per minute, callback 12/12, emergency 5/5; capacities 1–1000 and refills
  1–10,000/min; `deny_unknown_fields`, fail-fast validation, and safe `--check-config`/startup
  summary without raw invalid values; config file + service restart only, no live reload;
  `enabled = false` bypass for rollback). Added memory-only `ratelimit.rs` with bounded token
  buckets per `(from_id, chat_id)` for independent Message/Callback/Emergency streams, continuous
  per-second refill from per-minute rates, injectable clock, 512-entry bounded maps with idle GC/
  oldest eviction, album media-group one-token reservations per `(chat_id, media_group_id)` with
  covered members consuming no extra tokens and denied groups marked for a 15 s TTL so all items
  drop without tokens or partial inbox, at most one static content-free best-effort warning per
  chat per 60 s (callback drops silent), and pure emergency classification for `/cancel`/`/stop`
  including optional valid `@bot` suffix and no extra arguments, consistent with the command
  parser. Poller applies limits after allowlist/private admission and duplicate `update_id` check
  and before inbox insertion/parsing/backend/actions: over-limit updates advance the offset and
  are dropped with no inbox row, parse, pending-action consumption, queued change, or Telegram
  action; warning send failures log statically and never fail the poll loop; poll batches log
  `rate_limited` and drops log only identifiers/stream/warning flag with no content logs; SQLite
  schema is unchanged. Added config/CLI, rate-limit unit, and poller integration tests (bursts,
  continuous refill, stream/key isolation, emergency classifier parity, album one-token and
  denied-group TTL/expiry, bounded maps/eviction, disabled bypass, warning window, admission/private
  ordering, normal prompt pass, burst drops without inbox/backend, warning once per chat/60 s and
  failure, callback spam without answers/action consumption, 10-item album one token, denied album
  without partial inbox, duplicate no token consumption, `/cancel` and `/stop@bot` while Message
  is depleted, command bypass on drops, injected clock, and no content/base64/file ID/token leaks
  in logs/SQLite), and updated security I15/threats, architecture §5.15, configuration, runbook,
  isolation/README, STATE/NEXT. Main now includes P1.1 schema v10 merged in `51a4884`
  (Issue #109/PR #112). No bridge/menu/alias/mirror/cutover, model, host, deploy, unit, or
  production config changes; target host remains `f5d64a4`/schema v9.

- Schema v10 state scaffolding and migration safety (2027-01-02, Issue #109): implemented
  ADR-0007 P1.1 in `ghost-link-store` with schema version 10 and a transactional v9→v10 migration
  adding metadata-only `chat_settings` (`chat_id` primary key, `mode` default `pult` with
  `pult`/`bridge` check, `updated_at`), `session_aliases` (`id`, `chat_id`, trusted
  `project_name` config key, validated `session_id`, lowercase regex alias
  `^[a-z0-9][a-z0-9_-]{0,31}$`, `created_at`, per-chat unique alias and session constraints), and
  `bridge_cursors` (composite `(chat_id, session_id)` primary key, optional bounded non-whitespace
  `last_message_id`, optional non-negative `last_created`, `updated_at`) while preserving all
  existing tables and rows. Added typed `ChatMode` defaults/parse with upsert mode getters/setters,
  alias APIs with deterministic idempotent/replace semantics plus collision/cross-project/cross-chat
  isolation, resolve/list/delete, cursor get/upsert/delete/reset with per-chat/per-session
  isolation, input validation, corrupt-metadata `InvalidData` rejection, and safe metadata-only
  Debug/storage. File-backed migrations require a verified pre-migration backup at
  `<db_path>.pre-v10.bak` (mode `0600`, SQLite backup API, read-only verification of source schema
  version, `quick_check`, `integrity_check`, and pre-migration row counts; existing valid backups
  are reused, invalid/corrupt/wrong-schema/count-mismatched backups block migration without
  touching the live schema 9 database). Migration and version bump run in one transaction with
  post-migration `quick_check`/`integrity_check`, existing-table row-count preservation, and
  legacy/v2 `attachment_json` decode validation across `inbox`/`pending_actions`/`queued_prompts`;
  any failure rolls back to schema 9 and keeps the backup. Fresh databases create v10 directly;
  already-v10 opens are idempotent and do not touch backups; in-memory test stores skip only the
  file backup. Updated `scripts/health-check.py` and stdlib tests to default to expected schema 10,
  keep `--expected-schema 9` for rollback/transition, and verify presence of `chat_settings`,
  `session_aliases`, and `bridge_cursors` when expected schema is at least 10 (SKIP for schema 9).
  Added dedicated file-backed v9→v10 backup/verification/reuse/invalid-backup/rollback/fresh/
  reopen tests plus mode/alias/cursor validation and isolation tests, updated existing migration
  tests to final schema 10, and updated architecture/configuration/runbook/security/isolation/
  README/roadmap/Russian guide docs, `STATE.md`, and `NEXT.md`. No daemon `/mode`, alias, reverse
  mirror, rate-limit, or menu behavior; no TOML/unit/other script changes; no model changes; no
  host/deploy changes (host remains `f5d64a4`/schema v9 until deploy).

- Single-poller architecture and TUI bridge absorption decision (2027-01-02, Issue #105): added
  accepted `docs/adr/0007-single-poller-and-bridge-absorption.md` defining `ghost-linkd` as the
  sole Telegram poller after cutover with per-chat `pult`/`bridge` modes, bridge inbound through
  the daemon pipeline (allowlist/rate-limit/run/permissions/forms/outbox/media parity, Telegram
  marker and durable outbox final answers), bounded reverse user text/image mirroring with
  session-aware cursors, schema v10 (`chat_settings`, `session_aliases`, `bridge_cursors`,
  transactional migration/backup/verification/rollback), `[rate_limits]` defaults and new
  invariant I15, command-menu lifecycle, session aliases/switch markers, guarded emergency
  fallback, phased P0.3–P2.3 delivery with cutover/rollback steps, and explicit non-goals/
  alternatives. Updated `docs/adr/README.md` (next ADR 0008), `STATE.md`, and `NEXT.md` to record
  Issue #103 merged in `56ca024` (AGENTS.md model-switch ban), ADR-0007 PR awaiting review/merge
  (not merged), and P0.1 media live verification status (albums/PDF verified on `f5d64a4`; voice
  postponed/disabled, Issue #102 report still open). Docs-only; no code/config/units/scripts/tests/
  host changes.

- Russian owner guide for the local TUI bridge, `ghost-linkd`, hybrid single-poller mode, the `/projects` routing problem, and OpenCode project/session/tab selection (2027-01-02, Issue #100): added root `Мост_и_ghost-linkd.md` covering bridge architecture and media parity (text, images, albums, PDF, opt-in voice, reverse TUI→Telegram text/images), daemon commands and security/recovery behavior, handoff/health-check procedures, why `/projects` becomes a TUI prompt under the default bridge owner, and current multi-tab limitations/options (future ideas marked not implemented). Updated `STATE.md`, `NEXT.md`, and this changelog to record merged media PRs #96/#97/#98 (`1a1650f`/`1ef394a`/`f5d64a4`), operational local bridge parity outside the repository (Issue #99; no repo code changes), the new guide, and still-pending final host deploy/live verification. Docs-only; no code/config/units/scripts/host changes.

- Opt-in voice messages with bounded transcription (2026-12-31, Issue #95): implemented ADR-0006
  voice support in `ghost-link-core`, `ghost-link-tg`, `ghost-link-store`, `ghost-link-opencode`,
  and `ghost-linkd` with no local bridge, host/deploy, schema migration (v9 unchanged), or
  production voice enablement. Config adds optional `[voice] transcription_model` with strict
  plain `provider/model` syntax validation (absent/empty disabled, variants/whitespace/control/
  path/URL/backslash/traversal rejected fail-fast, unknown fields rejected, no raw values in
  errors/logs, `--check-config` side-effect free, log summary `voice_enabled` only; example
  commented out). Core adds `VoiceAttachment`/`MediaAttachment::Voice`/`MessageAttachment::Voice`
  with fixed `audio/ogg`, bounded `file_id`, optional positive `file_size` up to 1 GiB metadata
  (>10 MiB retained for pre-download refusal), duration 1–300 s, no filename, redacted `Debug`,
  `OggS` + `OpusHead`-within-first-64-bytes magic helpers, and constants
  `MAX_VOICE_ATTACHMENT_BYTES = 10 MiB`, `MAX_VOICE_DURATION_SECS = 300`,
  `MAX_TRANSCRIPT_CHARS = 20_000`; voice in albums/media groups stays atomically unsupported.
  Telegram parses only `message.voice` (valid `file_id`, integer duration 1–300, optional
  `mime_type` absent or trimmed/case-insensitive `audio/ogg`, optional positive bounded
  `file_size`, no filename); `audio` music files, stickers/video/combined media, malformed
  metadata, and voice in `media_group_id` become `Unsupported`; downloads reuse the validated
  `getFile`/file endpoint path with 10 MiB cap, 30 s timeout, disabled redirects, zero-byte
  rejection, and token/error scrubbing. Store schema remains v9: v2 `attachment_json` supports
  kind `voice` with `file_id`/`mime`/`file_size`/`duration_secs` (`duration_secs` optional only
  for voice; voice single-item only, no filename), rejects duration on image/PDF, missing/
  invalid voice duration, mixed/unknown/base64/data-URL/over-limit/corrupt metadata, and keeps
  legacy v9 single-image and v2 image/PDF decode unchanged; `Debug`/DB scans contain no
  transcript/audio/base64. OpenCode `ModelInfo` tolerantly parses safe `type` and
  `capabilities.input` (audio) without changing `/models`; new location-scoped
  `validate_transcription_model` (`GET /api/model?location[directory]=<trusted>&types=chat`)
  requires an exact enabled match with type `chat`/`transcription` and audio input and fails safe
  to false on errors/malformed/disabled/non-audio; new single-attempt 60 s `transcribe_audio`
  locally validates model ref/no variant and non-empty ≤10 MiB Ogg/Opus magic, posts
  `{model:{providerID,id},audio:{data:<base64>,mime:"audio/ogg",name:"voice.ogg"}}` to
  `POST /api/experimental/generate/transcription` with no retry, trims/validates non-empty
  ≤20,000-character `{data:{text,...}}` responses tolerating extra fields, and redacts `Debug`
  and errors (password/base URL/model/base64/data URI/filename/URI tokens) without logging the
  request body. Daemon wires the parsed config into `Dialogue` (default disabled): without config
  fresh/stale/busy/queued voice immediately gets `Voice messages are not enabled.` with no
  backend calls; fresh idle voice validates metadata/busy state, model availability against the
  current trusted project catalog, downloads+validates Ogg/Opus, transcribes once, and creates
  session/run only after a valid transcript; transcript is sent as-is as text-only prompt text
  (no `files`), never stored/logged/`Debug`, and never executes commands/forms even starting with
  `/`; model/download/magic/transcription failures are static refusals with no prompt/run/retry;
  prompt failure marks the run failed with `PROMPT_FAILED_REPLY` and no retry. Busy Queue/
  Interrupt actions and queued prompts store only Voice metadata (no transcript) and transcribe
  once at dispatch; queued failures clear in-flight, mark the run failed, send a static outbox
  notice, and never requeue/retry. Stale voice validates metadata before confirmation, shows
  `(voice message)`/caption plus `audio/ogg`, duration, and size metadata without file_id/filename
  (document-before-buttons when long), Discard/expiry never download/transcribe, Send anyway
  validates/downloads/transcribes once, and failures stay static no-retry. Help and unsupported
  media replies list the final supported media (text, images, PDF, voice) while `audio` music and
  other docs remain unsupported. Updated architecture (§5.14 voice flow), security (generalized
  I13 + new I14 voice invariant/threat/limits/deployment checklist), configuration, runbook
  (disabled default, refusals, enablement steps, mandatory live-verification gate with
  `opencode-go/mimo-v2.6-flash` only as example to verify, production remains disabled), isolation,
  README, roadmap, STATE/NEXT, and this changelog. Added config/core/tg/store/opencode/daemon
  tests (664 total passing: 66+4+26+54+8+5+53+54+383+10+1), including disabled fresh/stale/busy
  paths, fresh success/slash transcript/form bypass, model missing/disabled/non-audio/wrong-type/
  catalog error, metadata/oversize/magic/download/transcription/prompt failures with no retry,
  stale placeholder/metadata/discard/expiry/long document/confirmed failure, busy Queue/Interrupt/
  queued dispatch and failure no-requeue, log/DB redaction, and image/album/PDF regressions. No
  merge, deploy, host/config/unit/local bridge changes; voice is not live-verified and production
  remains disabled.

- Single PDF documents with bounded local extraction (2026-12-31, Issue #94): implemented
  ADR-0006 single non-album `application/pdf` support in `ghost-link-core`, `ghost-link-tg`,
  `ghost-link-store`, and `ghost-linkd` with no voice, local bridge, host/deploy, or schema
  migration changes. Core adds `PdfAttachment`, `MediaAttachment::Pdf`, `MessageAttachment::Pdf`,
  fixed `application/pdf` MIME, bounded validated `file_id`, optional positive `file_size` up to
  1 GiB metadata with >10 MiB retained for pre-download refusal, sanitized filename, redacted
  `Debug`, `%PDF-` magic helpers, validation helpers, and constants
  `MAX_PDF_ATTACHMENT_BYTES = 10 MiB`, `MAX_PDF_PAGES = 100`,
  `MAX_PDF_TEXT_CHARS = 100_000`, `PDF_EXTRACT_TIMEOUT_SECS = 10`; PDF in a media group is
  `Unsupported` so albums remain image-only and are refused atomically. Telegram parsing accepts
  exact trimmed/case-normalized PDF MIME documents, sanitizes filenames, rejects malformed/
  non-PDF/combined media, and reuses bounded `getFile`/download. Store schema remains v9 with no
  SQL migration: `attachment_json` v2 lists encode/decode kind `pdf` safe metadata alongside
  images, legacy v9 single-image objects still decode, and corrupt/unknown/base64/data-URL/
  invalid/over-count/mixed-PDF metadata is rejected with redacted `Debug`. New `ghost-linkd::pdf`
  module extracts validated bytes with fixed `pdftotext -q -enc UTF-8 -f 1 -l 101 <private> -`
  (bounded probe for the first 100 pages plus one extra), no shell, cleared environment plus
  minimal `PATH`, null stdin/stderr, 10 s timeout with kill+reap, unique `0600` temp file removed
  on every path. Raw stdout is split on poppler form-feed page separators, the trailing empty
  segment after the final separator is dropped, only the first 100 pages are kept/joined, and a
  detected 101st page (including an empty page) sets truncation; output has a 1 MiB raw read cap,
  a 100,000-char UTF-8-boundary cap, and a single fixed truncation marker, control stripping,
  typed static
  failures (empty/whitespace, timeout, non-zero, missing binary, I/O, invalid input), and an
  injectable test fake so CI does not require `poppler-utils`. Daemon fresh batching/queued
  dispatch downloads, validates `%PDF-`, and extracts once before prompt/session/run; prompt text
  is caption or `Please analyze the attached PDF document.` plus fixed
  `----- BEGIN EXTRACTED PDF TEXT -----`/`----- END EXTRACTED PDF TEXT -----` delimiters with no
  `files` entry; busy/stale/queued paths persist only safe metadata plus caption; stale validation
  refuses oversized/invalid metadata before confirmation, shows caption/`(PDF document)` and
  `PDF: application/pdf (...)`, sends long content as a document before buttons, and downloads
  only on Send anyway; Discard/expiry never download; failures are static with no automatic retry
  or replay; captions bypass commands/forms; logs/`Debug`/SQLite never contain file_id/filename/
  caption in logs, extracted text, PDF bytes/base64, or tokens (metadata only in `attachment_json`;
  existing text columns keep captions). Added core/tg/store/extractor/daemon tests (628 total
  passing, including 100/101-page probe, empty 101st page, page separation, and single-marker
  tests) and updated architecture (§5.13 PDF flow), security I13/threat model/deployment
  checklist (`poppler-utils` verification), configuration, runbook (PDF limits/refusals and
  `sudo -u ghostlink pdftotext -v` check; no automatic install), isolation, README, roadmap,
  STATE/NEXT, and this changelog. No merge, deploy, host/config/unit changes, and PDF has not been
  deployed or live-verified on the target host yet.

- Multi-image albums (2026-12-31, Issue #93): implemented ADR-0006 album support in
  `ghost-link-core`, `ghost-link-tg`, `ghost-link-store`, `ghost-link-opencode`, and
  `ghost-linkd` with no PDF/voice/local bridge/host changes. Core generalizes attachment
  metadata to bounded lists (`MediaAttachment`/`Attachment`, `MessageAttachment::Album`,
  `MAX_ALBUM_IMAGES = 10`, `MAX_ALBUM_BYTES = 30 MiB` decoded, validated bounded `media_group_id`,
  positive `message_id`, redacted `Debug`); Telegram parses media-group IDs/message IDs and album
  items atomically (any unsupported/malformed item refuses the album), keeps per-item 10 MiB and
  total 30 MiB download caps, and reuses safe path/magic/token scrubbing; store schema remains v9
  with no SQL migration, writes `attachment_json` v2 JSON lists (`version:2`, `attachments`
  array), decodes legacy v9 single-image objects as one-item lists, rejects corrupt/invalid/
  base64/data-URL/over-limit metadata, and redacts `Debug`; OpenCode `MAX_PROMPT_FILES` is raised
  8→10 with ordered file validation/redaction preserved. The daemon collects admitted album items
  in memory by `(chat_id, media_group_id)` across polls with 750 ms idle debounce, 3 s absolute
  max wait, 10-item and same-chat non-album flushes, deterministic `message_id` ordering, 1 s
  pending poll timeout, inbox-before-ack, duplicate suppression, and no replay of uncertain rows
  after restart; flushes atomically mark all rows dispatching/done around one merged fresh/stale
  prompt or one static refusal (direct send failure leaves rows dispatching). Fresh/confirmed/
  queued dispatch validates/prepares every image before one ordered prompt with safe names
  `image-1.<ext>`, ... or keeps single-image `image.<ext>`; captions join non-empty item captions
  or use `Please analyze the attached images.`, never execute commands, and bypass forms.
  Stale/busy/queued paths store only safe metadata lists plus captions, stale confirmations show
  full captions or `(image album, N images)` with per-item MIME/size metadata and document-first
  long content; stale album metadata is validated before confirmation so oversized/invalid/
  over-limit albums receive a static refusal with no pending action, keyboard, download, or
  internal `StoreError` (unknown reported sizes still confirm and enforce the decoded 30 MiB cap
  at dispatch); Send anyway re-downloads once, Discard/expiry never download, and failures are
  static with no retry. Logs/DB/Debug contain no file IDs, filenames, captions, base64, data URLs,
  or tokens. Updated architecture §5.12, security invariant I13 and threat model, configuration,
  runbook, isolation, README, roadmap, STATE/NEXT/CHANGELOG; added core/tg/store/opencode/daemon
  tests (593 total passing) while schema remains v9. No merge, deploy, host, config, or unit
  changes.

- Media attachments architecture decision (2026-12-31, Issue #91): added accepted
  `docs/adr/0006-media-attachments-albums-pdf-voice.md` (Status Accepted, Date 2026-12-31) based
  on the OpenCode 2.7.0 media spike and explicit owner request. The decision defines bounded
  multi-image albums (`media_group_id`, 1–10 photos or JPEG/PNG/WebP image documents, 750 ms idle
  debounce / 3 s maximum wait, deterministic ordering by `message_id`, 10 MiB per image and 30 MiB
  total decoded album, `MAX_PROMPT_FILES` 8→10, ordered OpenCode `files`, atomic validation and one
  no-retry prompt, combined captions or static fallback, stale/busy/queued safe metadata only),
  single `application/pdf` documents (exact MIME, sanitized filename, ≤10 MiB, local `%PDF-` magic,
  fixed-argv no-shell `pdftotext` with 10 s timeout, first 100 pages, max 100,000 extracted chars
  plus truncation marker, static polite refusal for encrypted/unreadable/empty/nonzero errors, raw
  PDF pass-through rejected by default, `poppler-utils` runtime dependency and deployment check),
  and Telegram `voice` only (Ogg/Opus with `OggS` + `OpusHead` magic, ≤10 MiB, duration 1–300 s,
  no prompt audio files, explicit `[voice] transcription_model` opt-in, location-scoped model
  validation with `audio` capability and chat/transcription type, experimental
  `POST /api/experimental/generate/transcription`, trimmed non-empty transcript ≤20,000 chars,
  transient prompt text that never executes commands/forms and is never persisted/logged,
  static refusals/no retries, no local STT dependency). Cross-cutting rules preserve
  allowlist/private-chat admission, no download/extraction/transcription before dispatch, one
  active run, no automatic replay, one-time TTL confirmations, stale captions plus per-item
  metadata without file IDs/filenames, silent strangers/groups, scrubbed errors, static logs,
  generalized I13 plus new I14 for voice transcription, and SQLite schema v9 `attachment_json` v2
  JSON list backward-compatible with the v9 single-image object (no SQL migration; health-check
  expected schema remains 9). Out of scope: mixed/PDF/voice albums, voice in albums, audio/music
  files, video, OCR, raw PDF/audio prompt files, outbound bot PDF/voice/albums, and Phase 5.
  Updated `docs/adr/README.md` (next ADR number 0007), `STATE.md`, `NEXT.md`, and this changelog;
  no code, config, units, scripts, tests, or host state changed.

- OpenCode 2.7.0 media attachments spike report (2026-12-31, Issue #88, PR #90, merged in
  `a0bdad6`): published `docs/spikes/2026-12-31-opencode-media-attachments/README.md` and 15
  sanitized fixtures covering the OpenCode prompt `files` schema, multi-image ordering and count
  acceptance up to 50 files, the 20,971,520-byte decoded per-file limit, PDF behavior with and
  without a `pdf`-capable model, prompt audio non-delivery to chat completions, and the
  experimental `POST /api/experimental/generate/transcription` endpoint/model discovery. Conclusion:
  use the ordered `files` array for albums with GhostLink-side limits/validation, local
  `pdftotext` for PDF text extraction, and optional explicit-model transcription rather than
  prompt audio; findings ground ADR-0006. No production code, configuration, or host state changed.

- Read-only hybrid health-check tool (2026-12-31, Issue #87, PR #89, merged in `e8be5f4`): added executable Python 3
  stdlib-only `scripts/health-check.py` with `--base-url` (loopback http/https only; default
  `http://127.0.0.1:4096`), optional `--db`, `--expected-schema` (default 9), `--skip-systemd`,
  `--skip-bridge`, `--skip-db`, `--json`, and `--timeout` (default 5 s). Checks
  `opencode.service` active+enabled, `ghost-linkd.service` disabled, the owner user bridge
  `ghostlink-telegram-bridge.service`, hybrid single-poller rules (both active FAIL, manual
  daemon window/no poller WARN, unavailable user bus SKIP), unauthenticated loopback `/api/info`
  requiring HTTP 401 with a JSON object, and optional SQLite checks opened via
  `file:<path>?mode=ro` (schema version, `PRAGMA quick_check`, `clean_shutdown` consistency with
  daemon state, aggregate active-run/outbox counts as WARN, attachment metadata row counts and
  FAIL on case-insensitive base64/data URL patterns; missing/unreadable/corrupt DB and missing
  columns fail safely). Human output uses static/aggregate `[PASS]/[WARN]/[FAIL]/[SKIP]` lines;
  `--json` emits `{ok, failures, warnings, checks:[{name,status,detail}]}`; exit codes are
  0/1/2. Never prints credentials, tokens, IDs, rows, message content, paths, response bodies,
  or raw exception text, and never mutates host state. Added 35 stdlib tests in
  `tests/test_health_check.py` (loopback HTTP mock + temporary SQLite fixtures), runbook/report
  `docs/isolation/2026-12-31-hybrid-health-check.md` (owner read-only host run: 5/5 PASS, exit
  0; privileged read-only DB check from a local admin context with `--skip-bridge --db`: schema 9,
  `quick_check` ok, `clean_shutdown` consistent, active runs 0, outbox pending/sending 0,
  attachment metadata rows 1 with 0 base64/data URL patterns, exit 0; SQLite opened with
  `mode=ro` only and failure/leak DB cases covered by unit tests), README/configuration/
  architecture/isolation/docs index updates, and `scripts/check-repo.sh` required-file entry. No
  Rust code, installed units, credentials, database content, or host state changed.

- Image attachments deploy and live verification recorded (2026-12-31, Issue #33/#84/#85, docs):
  release `ghost-linkd` built from main `4b5f4a1` (SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; root-only backups
  `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
  `/var/backups/ghostlink-4/ghost-link.db.pre-v9`) was deployed to the target host with SQLite
  schema v9 migrated in place from v8 preserving rows (`quick_check` ok before/after, active runs
  0, metadata-only attachment columns and no base64/data URLs in journal/DB; pre counts inbox 62,
  chat_state 1, runs 22, pending_actions 10, pending_forms 3, queued_prompts 0, outbox 50,
  runtime_state 3). The owner's local TUI bridge outside the repository was live-verified for
  images both directions (Telegram→TUI photos/image documents JPEG/PNG/WebP ≤10 MiB with
  caption/fallback and no echo; TUI→Telegram `sendPhoto` up to 4 images per message with escaped
  caption + italic signature and no echo; 16 forward + 15 reverse = 31 loopback bridge tests), and
  the GhostLink bot was live-verified with a real synthetic-caption JPEG photo through the real
  OpenCode Go provider (download/validation `bytes=5418`, durable outbox final answer
  `outbox_id=51`, real `shell` permission Once flow, 0 base64/data URLs in journal, SQLite
  metadata only). Cleanup recorded `clean_shutdown=1`, active runs 0, outbox 51 rows all done,
  schema v9; final state `opencode.service` enabled+active (health 401), `ghost-linkd.service`
  disabled+inactive (hybrid manual), local bridge active; no host config/hardening changes.
  Limits: one image per Telegram message, ≤10 MiB, JPEG/PNG/WebP only; no albums/grouping,
  voice/PDF/other documents, or outbound bot image attachments; the local bridge TUI→Telegram
  supports up to 4 images per message while the bot daemon stays single-attachment. Report:
  `docs/isolation/2026-12-31-image-attachments-live.md`.
- Incoming Telegram image attachments in the daemon (2026-12-31, Issue #33): allowlisted owners
  in private chats can send one photo or one JPEG/PNG/WebP image document (up to 10 MiB) with an
  optional caption. `ghost-link-core` adds bounded `ImageAttachment`/`ImageMime`/`MessageAttachment`
  metadata with redacted `Debug`, JPEG/PNG/WebP magic validation, a typed unsupported-media marker,
  and caption-as-prompt handling that never executes slash commands from images or `Debug`-leaks
  file IDs/filenames/captions. `ghost-link-tg` parses `message.photo` (deterministic largest
  `PhotoSize`) and image `document` metadata (MIME allowlist, sanitized filename, bounded sizes),
  maps captions to existing text, marks non-image/malformed media unsupported, and adds `getFile`
  plus Bot API file-endpoint download with validated relative paths, disabled redirects, 30 s
  timeouts, zero-byte rejection, hard 10 MiB streaming cap, and token/`file_id` scrubbing in
  errors/`Debug`. `ghost-link-store` bumps `SCHEMA_VERSION` to 9 with a stepwise v8→v9 migration
  adding nullable `attachment_json` metadata columns to `inbox`, `pending_actions`, and
  `queued_prompts` (safe metadata only: kind/`file_id`/mime/optional size/sanitized filename;
  never bytes/base64 or extra caption copies) while preserving existing rows, duplicate
  `update_id` suppression, and redacted `Debug`. `ghost-link-opencode` extends `PromptRequest`
  with `files: Vec<PromptInputFile>` omitted when empty (existing text-only JSON unchanged),
  validates inline `data:image/{jpeg,png,webp};base64,...` MIME/base64/magic/size and safe names
  before any HTTP call, scrubs prompt/files from API errors, redacts `Debug`, and keeps one
  no-retry prompt attempt. `ghost-linkd` downloads/validates images only after admission and at
  fresh/confirmed/queued dispatch, sends caption or fallback `Please analyze the attached image.`
  with a transient `files` data URL (`name: image.<ext>`), refuses unsupported/oversized/download-
  failure/unknown-or-mismatched-magic media with static polite replies and no OpenCode call or
  automatic retry, preserves attachment metadata across stale Send anyway/Discard/expiry
  confirmations (full caption or `(image attachment)` plus MIME/size, full document before
  buttons when long), busy Queue/Interrupt pending actions, and queued prompts, bypasses
  free-text form routing for images, keeps one active run/no-auto-replay/in-flight semantics,
  and logs only identifiers/static kinds/statuses/MIME/byte counts (never `file_id`, filename,
  caption, base64, or token). Help text and README/architecture/configuration/security/runbook/
  roadmap/STATE/NEXT docs updated. Tests: 562 tests + 1 doctest (core 56, opencode 84, store 53,
  tg 43, daemon 317 unit + 9 CLI; +54 new) including loopback mocks for parsing, `getFile`/
  download caps/path/token redaction, v8→v9 migration/round-trips, daemon end-to-end image
  documents/photo, captions/fallback, refusals, stranger/group silence, stale/busy/queued paths,
  download/prompt failures, form bypass, and log redaction; target host, units, credentials, and
  local TUI bridge were unchanged at this repository step (the bridge update and host
  deploy/verification were completed and live-verified later on 2026-12-31; see the entry above
  and `docs/isolation/2026-12-31-image-attachments-live.md`).
- `SuccessExitStatus=143` in `deploy/systemd/opencode.service` (2026-12-31, Issue #80): added the
  directive with a concise comment so a requested `systemctl stop opencode.service` (OpenCode
  2.7.0 exits 143 on SIGTERM) ends `inactive`/`Result=success` instead of failed until
  `reset-failed`; all other unit lines and hardening are unchanged. The host application was
  pending at this step and completed the same day (Issue #82; see the target-host verification
  entry below).
- Final production validation and `ProtectHome=read-only` unit sync (2026-12-31, Issue #78):
  recorded the completed bounded real-provider validation in
  `docs/isolation/2026-12-31-production-validation.md` — deployed release `ghost-linkd` built from
  main `53d9304` (Issue #76 model variant feature; SHA256
  `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`, previous binary root-only
  backup `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`); startup validation initially failed
  because `ProtectHome=true` hid trusted project paths under `/home`
  (`project <name> path must be an existing directory`), `BindReadOnlyPaths` did not help, and the
  installed unit was switched to `ProtectHome=read-only` (no bind lines; all other hardening lines
  unchanged; `/home` stays non-writable and OS permissions/ACLs protect owner home/SSH/non-trusted
  files; previous unit root-only backup
  `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`), with
  `deploy/systemd/ghost-linkd.service` synced to match. With the local Telegram TUI bridge handed
  off and real OpenCode Go configured (8 trusted projects, 10-rule baseline unchanged), validation
  passed `/help` (`/variant <name>`), `/projects` (8 trusted projects), `/models` (42 models
  including `opencode-go/deepseek-v4.1-flash`), `/variant max`/`turbo`/`default`,
  `/model opencode-go/deepseek-v4.1-flash#high`, a synthetic prompt returning `GHOSTLINK_REAL_OK`
  through the durable outbox (`attempts=1`), and a real permission card for
  `printf 'ghostlink-real-permission-ok\n'` approved Once (`decision="once"`) with outbox final
  delivery (`attempts=1`); `systemd-inhibit` remained honestly denied (`exit_code=Some(1)`, no
  sleep lock, hardening not weakened). Cleanup recorded `clean_shutdown=1`, active runs 0, runs 12
  done + 10 aborted, outbox 50 rows all done, `queued_prompts` 0, `quick_check` ok, schema v8;
  `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive (hybrid), local bridge
  active, config still OpenCode Go/no mock, permissions/credentials unchanged. Remaining
  follow-ups: optional `SuccessExitStatus=143` for clean `opencode.service` stops, the
  `systemd-inhibit` honest-denial vs narrow-polkit decision, hybrid manual `ghost-linkd`, and Issue
  #33 backlog; no full production-readiness claim beyond what was verified.
- Model variant selection (2026-12-31, Issue #76): added `/variant <name>` to select an advertised
  variant for the verified current session model (`/variant default` resets the variant without
  changing the model) and extended `/model` to accept an optional `provider/model#variant` suffix
  (`#default` resets; plain `/model provider/model` keeps its existing behavior). Catalog
  `variants` arrays from `GET /api/model` are parsed tolerantly into validated, deduplicated,
  bounded IDs while malformed metadata is ignored; named variants must be advertised by the
  selected enabled catalog model, otherwise the command is refused with a safe static reply listing
  the bounded sorted available variants (or a no-variants reply) and no backend mutation. Both
  commands keep the preconditions and single `POST /api/session/{id}/model` call (omitting
  `variant` for default/plain), log only static info, render `#variant`/`#default` in `/status`
  when reported, keep schema v8, and are listed in `/help`, the Telegram command menu, `README.md`,
  and docs.
- Applied production configuration report (2026-12-31, Issue #74): recorded the target-host
  deployment state in `docs/isolation/2026-12-31-production-configuration.md` —
  `/etc/opencode/opencode.json` uses the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule permission
  baseline unchanged; the OpenCode Go OAuth credential was imported into the agent-owned OpenCode
  data store (`/var/lib/opencode/data/opencode/opencode.db`, `0600` under `0700`) with
  `opencode auth import --standalone`; the real provider probe succeeded (`finish=stop`, synthetic
  `GHOSTLINK_PROBE_OK`, temporary session deleted, 42 models including
  `opencode-go/deepseek-v4.1-flash`); the current bot token was kept without rotation; hybrid
  systemd enablement has `opencode.service` enabled/active on loopback `4096` (OpenCode 2.7.0)
  and `ghost-linkd.service` disabled/inactive for manual starts with the local Telegram TUI bridge
  active and owning the bot by default; and 8 trusted projects (7 from the owner's projects root
  plus the existing test project) were configured with ACLs and scoped git `safe.directory`
  entries, with `--check-config` passing as `ghostlink`. Documented the credential-storage nuance
  and re-import/rotation outline in `docs/secrets.md`, current hybrid state/handoff/triage in
  `docs/runbook.md`, and updated current status in `docs/configuration.md`, `docs/isolation.md`,
  `docs/architecture.md`, `docs/roadmap.md`, `README.md`, `docs/README.md`, `STATE.md`, and
  `NEXT.md`. Limits: a bounded manual GhostLink validation window with the real provider, bridge
  handoff, and real trusted projects remains the final validation step; `SuccessExitStatus=143`
  for clean `opencode.service` stops and the `systemd-inhibit` honest-denial policy remain open;
  no full production-readiness claim. No code, scripts, unit files beyond enablement state, or
  hardening changed.
- "Bot is silent" and laptop operations runbook (2026-12-31, Issue #72): added `docs/runbook.md`
  with read-only status checks, ordered triage (single bot-token poller ownership with the local TUI
  bridge, service/watchdog/crash markers, Telegram backoff and OpenCode SSE reconnect, stale-message
  and >24-hour offline-gap notices, pending permissions/forms, durable outbox), graceful stop/start
  and sleep/wake operations, `systemd-inhibit` honest denial, credential/config hygiene and rotation
  outline, safety rules, and open production decisions; linked from `README.md` and
  `docs/README.md`. No code, units, scripts, or credentials changed.
- Optimized GhostLink branding logos (2026-12-31, Issue #70): added transparent
  RGBA WebP assets under `assets/branding/` — `ghostlink-logo-vertical.webp`
  (1024×1536), `ghostlink-logo-horizontal.webp` (1600×560), and
  `ghostlink-icon.webp` (512×512) — with source, optimization, and usage notes
  in `assets/branding/README.md`.
- Gate G4 live smoke evidence report (2026-12-31, Issue #68): documented the target-host live
  verification on the deployed `03df7c2` binary and schema v8 — exclusive owner-driven Telegram
  smoke (`/status`, `/projects`/`/project`, `/new`, `/models` with the known cold-start warm-up,
  `/model`, `/sessions`, streaming drafts plus durable outbox final answers, `/cancel`, native
  draft Stop, permission Once/Deny, form option/Cancel, stale confirmation Discard, and >24-hour
  offline gap notice), laptop sleep/wake recovery (unchanged MainPIDs, `NRestarts=0`, no crash
  notice, post-wake `/status` intact), and a live `systemd-inhibit` probe that was honestly denied
  under the hardened service user (`exit_code=Some(1)`, no sleep lock held, hardening unchanged).
  Recorded cleanup (`clean_shutdown=1`, active runs 0, outbox 32 rows all `done`, `quick_check`
  ok, schema v8, config `stale_message_secs=300` restored, unchanged permissions, temporary stack
  and mock stopped, listeners closed, units inactive/disabled, local Telegram TUI bridge active)
  in `docs/isolation/2026-12-31-gate-g4-smoke.md`. Also recorded limits (Send anyway,
  reconciliation, and outbox HTTP 429 retries not pressed individually live) and remaining
  production decisions (real trusted provider replacing the mock with the 10-rule baseline,
  credentials/token rotation, unit enablement, bot-silence/laptop runbook, optional inhibit
  policy, and optional `opencode.service` stop exit-code cleanup); not a full
  production-readiness claim.
- Emoji category headers for Telegram reports (2026-12-30, Issue #66): `scripts/telegram-report.py`
  now sends only text HTML `sendMessage` chunks and generates a header with an emoji category
  marker (`trace` 🔍, `status` 📊, `report` 📄 / `report.milestone` 🏁, `question` ❓, `warning` ⚠️,
  `error` ❌, `security` 🔒) before `<code>[CATEGORY · type.subtype]</code> · Pn`. Keeps
  `--type`/`--priority` validation, bare-category defaults, HTML-safe chunking to 4000 UTF-16
  code units, `--plain`, silent defaults for `trace`/`status` with `--silent`/`--loud`, and the
  secret-free `--dry-run` plan. Removed the image upload path, its form-data payload builder, the
  opt-out flag, and the unused image card files and README; updated skill, agent docs, and stdlib
  loopback tests.
- Live Phase 4 redeploy and Gate G4 technical smoke (2026-12-30): the target host was updated to
  main `03df7c2` with `ghost-linkd` SHA256
  `784cb5dda571e22228457f7c579bff5ee67d3e6b0037ffe8c64763608e987d88` (`root:root`, `0755`) and
  the `deploy/systemd` units (`ghost-linkd.service` `Type=notify`, `NotifyAccess=main`,
  `WatchdogSec=60`, `TimeoutStartSec=30`, `TimeoutStopSec=20`, `Restart=on-failure`/`RestartSec=5`;
  `opencode.service` stays `Type=simple`/`Restart=on-failure`). SQLite migrated in place from
  schema v6 to v8 preserving existing rows (`inbox` 16 done, `chat_state` 1, `runs` 6,
  `pending_actions` 1 `busy_choice`; new `outbox` 0 rows and `runtime_state` 2 rows; active runs
  0; `PRAGMA quick_check` ok). The non-interactive technical smoke verified `systemd-analyze
  verify`, `--check-config`, OpenCode 2.7.0 health, `Type=notify`/`READY` startup, `kill -9`
  restart after 5 s with one content-free outbox crash notice delivered, OpenCode restart SSE
  reconnect with backoff, watchdog timeout (`SIGSTOP` > 60 s) restart with SIGABRT and a second
  crash notice, graceful stop with `clean_shutdown=1`, and unchanged isolation
  permissions/listeners; the temporary stack and mock LLM were stopped and units remain disabled
  at boot. Sanitized report: `docs/isolation/2026-12-30-live-redeploy-4.md`. Gate G4 remains open
  (interactive owner-driven live Telegram smoke, laptop sleep/wake, live `systemd-inhibit` probe,
  real trusted provider, credentials rotation, and unit enablement decisions pending); not a
  production-readiness claim.
- Phase 4.4 laptop/systemd operations (2026-12-30): `ghost-linkd` adds a minimal dependency-free
  `sd_notify` client over `std::os::unix::net::UnixDatagram` for `NOTIFY_SOCKET` filesystem paths
  and Linux abstract `@name` sockets (unset/empty no-op; strict validation; 4 KiB message cap;
  static one-time sanitized failure warnings) and sends `READY=1` after credentials, Telegram
  setup, lifecycle markers, the outbox worker, sleep-inhibitor monitor, watchdog, and loop tasks
  are ready, `STOPPING=1` on shutdown, and `WATCHDOG=1` every `WATCHDOG_USEC/3` clamped to 1 s–1 h
  (honoring `WATCHDOG_PID`; invalid/zero/mismatched values disable). SIGTERM/SIGINT now trigger a
  graceful shutdown that cancels Telegram polling and OpenCode SSE loops/backoffs via a
  `tokio::sync::watch` signal (cancelling pending HTTP/SSE waits and bounded-waiting/aborting
  background tasks), aborts streaming draft workers and pending expiry tasks, stops the outbox
  worker without discarding persisted pending rows, sends
  `STOPPING=1`, releases the sleep inhibitor, persists `runtime_state.clean_shutdown=1`, and exits
  0; a crash/SIGKILL leaves the marker `0`. While `store.active_runs()` is non-empty, a background
  monitor (1 s poll) holds one best-effort
  `systemd-inhibit --what=sleep --who=GhostLink --why=Active OpenCode run --mode=block cat` child
  with piped stdin, `/dev/null` output, and a cleared environment containing only a minimal `PATH`;
  idle/shutdown closes stdin and releases/reaps the child (bounded grace, kill fallback), while
  spawn errors/early exits log static error kind/exit status once and are retried only on the next
  idle→active transition. Schema v8 `runtime_state` adds numeric `clean_shutdown` and
  `last_started_at` (no migration; constants in `ghost-link-store`); after an unclean previous exit
  startup enqueues one fixed content-free restart notice per allowlisted positive private chat
  through the durable outbox with dedupe key `crash-restart:<previous_started_at>:<chat_id>` and
  wakes the worker, while first start and clean restart stay silent; markers are updated only after
  fallible startup steps and before `READY=1`, and clean marker 1 is written after tasks stop.
  `deploy/systemd/ghost-linkd.service` now uses `Type=notify`, `NotifyAccess=main`,
  `WatchdogSec=60`, `TimeoutStartSec=30`, `TimeoutStopSec=20` while keeping `Restart=on-failure`,
  `RestartSec=5`, and all hardening lines; `opencode.service` stays `Type=simple` with a comment
  that OpenCode 2.7.0 does not emit `sd_notify` and is restarted by `Restart=on-failure`.
  Long-task completion remains covered by existing final-answer/run-notice outbox delivery.
  Docs updated (`architecture` §5.11 + failure table, `roadmap`, `security`, `isolation`,
  `configuration`, `README`, `STATE`, `NEXT`) with Gate G4 remaining pending live verification and
  the target host still on `33445d4`/schema v6/units disabled. Workspace total: 508 tests plus 1
  doctest (new +27 daemon unit tests, 262→289: notify 9, lifecycle/crash marker 9, sleep inhibitor
  7, event-loop shutdown 1, poll-loop shutdown 1); no new crates (`deny.toml` unchanged), no
  schema migration, no unsafe code, no real systemd/D-Bus/polkit/network/secrets/host changes.
  Limitations: sleep inhibition is best-effort and may be denied by polkit under the hardened
  service identity (and requires `systemd-inhibit` on `PATH`); the inhibitor reacts within one poll
  interval; watchdog restarts only after the configured timeout; a crash after the startup marker
  update but before `READY=1` can produce a restart notice; live `kill -9`/OpenCode restart/laptop
  sleep/wake and target-host `systemd-analyze verify`/unit checks remain for Gate G4/redeploy.
- Phase 3.3 native Telegram draft Stop (2026-12-30): `ghost-link-tg` adds `DraftOptions`
  (`can_stop`/`keep_on_stop`, omitted from JSON when `false`) and
  `send_message_draft_with_options` while keeping the existing `send_message_draft` call shape
  compatible; streaming drafts request both flags `true` so Telegram shows the Stop button and
  keeps the draft visible on stop. `getUpdates` parses `stopped_message_generation` into a typed
  `Update::StoppedMessageGeneration` carrying only `update_id`, optional numeric `chat.id`/chat
  kind, positive `draft_id`, and optional positive `message_thread_id` (no `from.id` or raw
  payload; extra fields ignored, malformed/missing fields stay absent or become `Unsupported`).
  `ghost-link-core::ingress` adds pure `admit_stopped_generation` requiring a strictly private
  chat with a positive numeric `chat.id` in the allowlist and a positive `draft_id`, with silent
  rejection reasons for missing/invalid chat, non-private chats, non-allowlisted chats, and
  missing/non-positive draft IDs; existing `admit_update`/`admit_callback` semantics are
  unchanged. The `ghost-linkd` poller handles stopped updates without `inbox` rows: rejected
  updates advance the offset with no Telegram/backend action, admitted stops call
  `Dialogue::handle_stopped_generation(chat_id, draft_id)` before acknowledging, and
  `PollReport.stopped` counts admitted stops (rejected/unsupported counts unchanged otherwise).
  Only an active run with `id == draft_id` and `run.chat_id == chat_id` is eligible; an atomic
  per-run native-stop claim allows at most one OpenCode interrupt (`?resume=false`) per run.
  Stops stop and suppress drafts for that run (including after interrupt failure), clear queued
  prompts on success (aligned with `/cancel`), send no immediate chat reply or callback answer,
  and leave terminal cleanup/`RUN_ABORTED_NOTICE` to the interrupted SSE event or reconciliation.
  Duplicate, replayed, unknown, inactive, wrong-chat, malformed, stranger, and group/channel
  stops are ignored safely without extra interrupts or state mutation. Interrupt failure keeps
  the run and queue unchanged, logs only identifiers and static error kind/status, enqueues one
  static informational notice through the outbox, and never retries automatically; duplicate
  stops cannot re-interrupt or re-notify. Schema stays v8 (no migration), no new crates
  (`deny.toml` unchanged), and no real network/secrets/host changes; the target host remains on
  `33445d4`/schema v6/units disabled. Workspace total: 481 tests plus 1 doctest (new +14: core
  +3 admission tests, Telegram +3 stopped-parsing/draft-flag/validation tests, daemon +8
  dialogue/poller/events tests including draft suppression, queue policy, one-interrupt claim,
  failure notice, offset advancement, no-content logs, and SSE aborted notice). Limitations: the
  native-stop claim and draft suppression are in memory (a crash after a successful interrupt
  before offset acknowledgement allows a redelivered stop to interrupt once more after restart);
  an already in-flight draft request may reach Telegram once at stop; a stop racing with normal
  completion may still deliver the final answer; the interrupt-failure informational notice is
  outboxed and may be delayed or retried.
- Phase 4.3.1 open-confirmation reconciliation (2026-12-30): `ghost-link-opencode` adds
  `session_permissions` (`GET /api/session/{id}/permission`) and `session_forms`
  (`GET /api/session/{id}/form`) with safe session-ID validation before path creation,
  single-attempt Basic-auth requests, tolerant `{data:[...]}` parsing, non-empty ID/session-ID
  consistency checks, safe form IDs, optional form `state`/unknown-field tolerance, and sanitized
  session-scrubbed errors. `ghost-link-store` adds targeted
  `invalidate_pending_permission_action_for_session` (atomic key/session/kind-checked consume
  isolating busy/form/stale/other-session rows) with no schema change (schema stays v8).
  `ghost-linkd` extends startup/SSE-reconnect reconciliation to collect relevant sessions (active
  runs, unconsumed local permission actions, active forms; safe IDs, deduplicated, capped at 64),
  fetch pending permissions and forms without holding the store mutex across awaits, and fail
  safe per session on any transport/API/malformed response (local actions/forms/UI kept untouched,
  static ID/error-kind/HTTP-status logs only, no automatic permission/form decision or cancel,
  other sessions continue, local expiry/resume still runs). When both reads succeed, local
  permission actions absent server-side are atomically consumed per key/session with expiry tasks
  aborted and stale keyboards removed best-effort without `reply_permission`; local active forms
  absent or reporting a non-`pending` state are invalidated to cancelled with content/action
  cleanup and no `cancel_form`. Server-pending permissions/forms unknown locally pass through the
  normal handlers (active-run positive-private owner, full escaped content/document-before-
  buttons/controls, TTL actions/expiry, fail-closed delivery deny/cancel, no auto decisions);
  locally active confirmations still pending server-side keep keys/keyboards/Always/sibling state
  and form progress, seen/consumed permissions and active/submitting/terminal forms are never
  recreated, reset, or resubmitted, and repeated passes create no duplicate UI. Workspace total
  467 tests plus 1 doctest (new +26: opencode +6 client list/fixture/validation/mock tests, store
  +1 targeted invalidation test, daemon +19 reconcile/SSE-connect tests covering recovery/dedup/
  long documents/failures/invalidation/progress/Always+siblings/fetch+malformed/multi-session/
  inactive/seen+terminal/submitting/TTL/no-content logs); no new crates (`deny.toml` unchanged),
  no real network/secrets/host changes; target host remains `33445d4`/schema v6/units disabled.
  Limitations: reconciliation runs only at startup/SSE reconnect; failed reads leave local
  confirmation UI until a later successful pass or TTL expiry; recovered permission UI omits the
  event `Working directory:` line because the session list endpoint does not carry it; a
  confirmation whose earlier reply failed remains pending in OpenCode until the run ends/
  interrupts/expires elsewhere but is never re-shown or resubmitted automatically; narrow crash
  windows remain around server-read→action-create/keyboard-send.
- Phase 4.3a recovery part 1: stale Telegram update confirmation and >24-hour offline gap
  reporting (2026-12-30): `ghost-link-core::ingress` adds `CallbackAction::StaleMessageConfirm`
  (`sa:<key>`) and `CallbackAction::StaleMessageDiscard` (`sd:<key>`) with strict parser/64-byte/
  16–32 lowercase-hex key validation, `is_stale_message()`, and redacted `Debug`, plus exported
  `is_message_stale(message_date, now, stale_after_secs)` using the strict boundary
  `now - message_date > stale_after_secs` (equal threshold and future clock-skew timestamps are
  fresh; arithmetic in `i128`). `ghost-link-store` adds schema v8 via stepwise v7→v8 migration
  preserving all existing rows and tables: `runtime_state(key, value, updated_at)` stores small
  non-content numeric markers such as `last_poll_at` with validated 1–64 lowercase ASCII/digit/
  underscore keys and `get_runtime_state`/`set_runtime_state`; `PENDING_ACTION_KIND_STALE_MESSAGE`
  (`stale_message`) reuses `pending_actions`/`prompt_text` with kind/user/chat/TTL atomic take,
  redacted `Debug`, `list_unconsumed_stale_message_actions`, and atomic
  `claim_expired_stale_message_action` that only claims expired stale actions. `ghost-linkd`
  wires `timeouts.stale_message_secs` (default 300) and an injectable clock: admitted messages
  older than the threshold are checked before command/form/busy/prompt handling, create one
  durable one-time TTL (`confirmation_ttl_secs`) `stale_message` action, and receive a direct
  interactive confirmation showing the full HTML-escaped original text (or a
  `stale-message-<short>.txt` document before the buttons when over 3500 UTF-16 units) with
  **Send anyway** / **Discard** buttons; document upload failure shows no buttons, creates no
  action, and sends a fail-closed notice; keyboard send failure consumes the action and notifies
  fail-closed while the inbox row completes so the offset advances without execution. Confirm
  atomically consumes the action, removes the keyboard best-effort, and dispatches the stored
  original once through the normal fresh path (same strict command parser; plain text uses
  normal current prompt/busy/queue/free-text form logic and is never routed to forms/busy before
  confirmation); prompt failures keep existing no-automatic-retry semantics. Discard consumes and
  clears the keyboard with no backend/session/prompt change. Expired, wrong-user, wrong-chat,
  group, malformed, wrong-prefix, double-clicked, and replayed callbacks answer unavailable and
  never execute; pending stale actions persist across restarts, expired actions are rejected
  lazily and cleared with one notice on reconciliation, unexpired actions stay confirmable, and
  no background expiry timer is added. The poller records `runtime_state.last_poll_at` after
  every successful `getUpdates` response (including empty polls; failed polls leave it
  unchanged), never reports on first start, treats future timestamps/backwards clock as non-gaps
  without regressing the marker, and on a strict >86,400-second gap enqueues once per incident one
  `OFFLINE_GAP_NOTICE` per allowlisted numeric user ID (positive private chat) through the
  durable outbox with dedupe key `offline-gap:<previous_poll_at>:<chat_id>` before advancing
  `last_poll_at` (restarts/polls and crash-before-marker-update do not duplicate; a new separate
  incident reports again). Stale messages after a gap still require confirmation; poller logs
  carry only gap seconds and recipient/insertion counts (no user IDs or notice text), and stale
  message text, stored prompt text, and callback keys are never logged or exposed in `Debug`.
  Workspace total 441 tests plus 1 doctest (new +25: core +2 for stale callbacks and freshness,
  store +4 including v7→v8 migration and stale/runtime-state store behavior, daemon +19 covering
  stale command/plain text/long document/failures/TTL/wrong-user/expiry/reconcile/restart/form/
  busy/duplicate/no-content-log flows, and gap first-start/boundaries/failed poll/outbox
  recipients/dedupe/restart/clock-skew/extreme-gap/stale-after-gap/no-ID-log flows); no new
  crates (`deny.toml` unchanged), no real network/secrets/host changes; target host remains
  `33445d4`/schema v6/units disabled. Limitations: gap reports on the first successful poll
  (not before a failed first poll); stale expiry UI cleanup is lazy/reconcile-only; narrow
  crash windows remain around stale action-create→keyboard-send and consume→dispatch (one-time
  safe, no duplicates); stale messages without usable text get the static only-text reply and no
  action. Phase 4.4 laptop/systemd operations, native draft Stop, and Gate G4 remain pending.
- Phase 4.2 durable Telegram delivery outbox (2026-12-30):
  `ghost-link-tg` exposes `MAX_RETRY_AFTER_SECS = 86_400` and `TelegramError::retry_after()` and
  parses `parameters.retry_after` only for HTTP/error code 429 as a positive JSON integer clamped
  to 86,400 seconds; missing, malformed, zero, negative, fractional, non-integer, or non-429
  values yield `None`. Low-level client methods remain single-attempt, token-safe, and without
  automatic retry.
  `ghost-link-store` adds schema v7 via stepwise v6→v7 migration preserving all existing rows and
  tables: `outbox` stores `id`, positive `chat_id`, `kind` (`text`/`html`/`document`), BLOB
  `payload`, optional `fallback_payload`, `parse_mode`, `filename`, `caption`, `purpose`
  (`notification`/`final_answer`/`run_notice`), optional `run_id`, unique optional `dedupe_key`,
  `status` (`pending`/`sending`/`done`/`failed`/`superseded`), `attempts`, millisecond
  `next_attempt_at`/timestamps, optional `sent_message_id`, and static `last_error_kind`.
  Atomic batch enqueue with dedupe, strict global-FIFO single claim, retry reschedule, done/failed
  transitions, interrupted-`sending` recovery, HTML-to-plain fallback conversion for current and
  later final-answer chunks, atomic document supersede+chunk insertion, run-state/active-count
  queries, bounded validation, and redacted manual `Debug` (payload/fallback/filename/caption
  hidden) are implemented. Terminal rows scrub content columns and `PRAGMA secure_delete=ON`
  overwrites freed cells; minimal metadata/dedupe keys remain for idempotency. Outbox timestamps
  use Unix milliseconds and claims are strict global FIFO by ID (one slow chat/item can delay
  later items; document fallback chunks are newly appended rows).
  `ghost-linkd` starts one background outbox worker at daemon startup; it wakes on enqueue and the
  next due time, never holds the store mutex across network awaits, recovers interrupted `sending`
  rows to due-now pending, and processes rows in order. Replies, notices, and final answers
  (HTML/plain chunks or Markdown document) are enqueued with survival across restarts; HTTP 429
  schedules exactly at `retry_after` (never earlier; missing/zero/malformed falls back to bounded
  exponential backoff+jitter), while transport drops/timeouts/5xx retry with base 1 s, 5 min cap,
  and jitter in `[base/2, base]`, continuing across a simulated 10-minute outage. Non-retryable
  4xx mark rows failed with static logging; HTML 400 parse/entity/tag rejection converts current
  and subsequent final-answer chunks to plain text immediately; transient document failures retry
  while permanent rejection atomically falls back to chunked delivery. Final-answer rows use
  deterministic `final:<run_id>:document`/`final:<run_id>:chunk:<index>` dedupe keys and a run
  becomes `Done` only after every row is delivered; reconciliation skips already-queued final
  answers and finalizes runs whose rows were delivered before a crash. Queued next prompts start
  only after terminal final-answer/run-notice delivery and cleanup; permanent final-answer failure
  marks the run `Failed` and enqueues one deduplicated notice without replaying the prompt.
  Interactive busy/permission/form keyboards and documents, cleanup edits,
  `answerCallbackQuery`, and `sendMessageDraft` remain direct and ephemeral (never outboxed or
  retried; fail-closed and one-time TTL action semantics preserved); informational notices after
  fail-closed denials may use the outbox. Logs contain IDs/kinds/statuses/attempts/numeric API
  codes/static error kinds only—never content, tokens, or Telegram error descriptions. Ambiguous
  timeout/crash after Telegram accepted an informational send may duplicate that message; actions
  never duplicate, and narrow crash windows remain between terminal transition/cleanup and
  starting the next queued prompt. Workspace total 416 tests plus 1 doctest (new +23: Telegram
  client +1, store +6 including v6→v7 migration and outbox unit integration, daemon +16 including
  worker/dialogue retry, 429 timing, 10-minute backoff, final-answer gating/reconcile/restart,
  HTML/document fallback, interactive exclusion, redaction/no-content logs). No new crates
  (`tokio` `sync` feature enabled for the worker wake/shutdown primitives; `deny.toml` unchanged),
  no real network/secrets/host changes; target host remains `33445d4`/schema v6/units disabled.
- Phase 4.1 throttled Telegram streaming drafts (2026-12-30): `ghost-link-tg` adds
  `send_message_draft` for Bot API `sendMessageDraft` with validation before network (positive
  private `chat_id`, positive `draft_id`, text <= 4096 UTF-16 code units, empty text allowed),
  strict `true` result parsing, token-safe sanitized errors, and single-attempt no-retry behavior.
  `ghost-link-opencode` adds minimal tolerant decoders for `session.text.started`,
  `session.text.delta`, `session.text.ended`, and `session.tool.*` lifecycle events
  (`SessionTextStarted`, `SessionTextDelta`, `SessionTextEnded`, `SessionToolEvent`,
  `ToolEventStatus`) with redacting `Debug` implementations and no raw input/argument/command/error
  decoding. `ghost-linkd` adds a per-active-run streaming draft controller and background sender:
  accumulates assistant text (authoritative `ended` parts, stale late deltas ignored), shows only
  a short sanitized tool name/status line (`Tool: <name> — running/completed/failed`, generic
  fallback; strict ASCII identifier <= 32 chars), flattens control characters, truncates safely on
  Unicode scalar boundaries to 4096 UTF-16 units with an ellipsis, sends changed-only coalesced
  previews throttled to at least 1 second (production default 1s, configurable in tests), uses the
  positive run ID as a distinct positive `draft_id`, targets only positive private chats for
  sessions with an active GhostLink run, ignores malformed/unknown/other-session/duplicate/stale
  events without content logs, and treats draft send failures as non-fatal with static error
  kind/code debug logs. Pending draft tasks are aborted and awaited before final normal-message
  delivery, terminal notices, `/cancel` or successful interrupts, queued next runs, and
  reconciliation stale cleanup; drafts are ephemeral and never persisted in SQLite (schema
  remains v6) or logged. Final answer delivery, permissions, forms, queue, recovery semantics, and
  `send_assistant_answer` remain unchanged. Loopback mock/unit tests cover the Telegram client
  payload/validation/true-only/error redaction/no-retry, OpenCode fixture decoders and Debug
  redaction, pure controller throttling/coalescing/changed-only/truncation/tool line/dedup,
  text+tool draft integration, malformed/other-session/non-private ignore, non-fatal draft
  failures, final normal send after drafts, abort-before-final, cancel/queued next-run distinct
  draft IDs, per-chat/session isolation, reconcile cleanup, and no-content log capture; workspace
  total 393 tests plus 1 doctest (new +19: Telegram client +3, OpenCode contract +2, daemon +14);
  no new dependencies (`deny.toml` unchanged), no real network/secrets, and no target-host
  redeploy for Phase 4.1 yet (host remains `33445d4` schema v6, temporary stack stopped, units
  disabled). Native draft Stop (`can_stop`/`stopped_message_generation`) remains pending.
- Phase 3.4 live redeploy evidence report (2026-12-29): documented the target-host redeploy of
  main `33445d4` — `ghost-linkd` rebuilt (SHA256
  `f7990f16663586330916580b26bbe2190ee485a39dcfe6e8a938768edfd779e3`) and installed as
  `/usr/local/bin/ghost-linkd` (`root:root` `0755`), previous binary/config/database/units backed
  up in a root-only directory, current `deploy/systemd/ghost-linkd.service` and
  `deploy/systemd/opencode.service` installed (`root:root` `0644`, `XDG_CONFIG_HOME=/etc`),
  `systemd-analyze verify` and `ghost-linkd --check-config` passed. Recorded the in-place SQLite
  v3→v6 migration preserving all rows (`inbox` 16 done, `chat_state` 1 with session, `runs` 6 with
  5 done/1 aborted, `pending_actions` 1 consumed `busy_choice`, `queued_prompts` 0; post-start
  `pending_forms` 0, `queued_prompts` 0, active runs 0, `quick_check` ok, new `pending_forms`
  table and v4/v5/v6 columns/indexes) and the startup smoke with OpenCode 2.7.0 and the loopback
  mock provider (services active, stable `MainPID`/`NRestarts=0`/`Result=success`, `/api/info`
  401/200 v2.7.0, sanitized journal with 0 WARN/ERROR and no secrets, expected Telegram command
  menu, loopback-only listeners 4096/14099, untouched unrelated service on 49374, unchanged
  permissions). Documented the cold-start model-catalog warm-up nuance (0 models before any
  session; 10 enabled chat models including `mockmock/mock-model` after session creation/warm-up;
  temporary smoke session deleted) in `docs/isolation/2026-12-29-live-redeploy-3.4.md`. The
  temporary stack was stopped after the smoke and both units remain disabled at boot; interactive
  owner-driven live Telegram smoke, real trusted provider replacement, credentials/rotation, and
  unit enablement remain open, with no full production-readiness claim.
- Phase 3.4b model listing and selection: `ghost-link-core` adds strict no-argument `/models` and
  one-argument `/model <provider/model>` parsing (first `/` splits provider and model; bounded safe
  provider/model identifier validation allowing `.`, `_`, `-`, and provider-qualified model IDs
  with `/`, `:`, `@`; no whitespace/control/`..`/`//`/URL/query characters; content-free errors
  and redacted `Debug`) plus exported validators. `ghost-link-opencode` adds typed `ModelRef`,
  optional `Session.model`, minimal tolerant `ModelInfo` (ignoring unknown metadata fields),
  `list_models(directory)` (`GET /api/model?location[directory]=...&types=chat`, exact trusted
  directory query encoding, safe bounded returned IDs, directory and credential error scrubbing,
  single attempt), and `set_session_model(session_id, model)` (`POST /api/session/{id}/model` with
  `{"model":{"id":...,"providerID":...}}` plus optional serialized variant, validates session and
  model/variant before network, expects `204`, scrubs model values and credentials from API
  errors, single attempt). `ghost-linkd` implements `/models` (read-only and allowed during active
  runs; enabled chat models only; deduplicated and sorted by provider/model; sanitized/truncated
  names; optional `(current)` marker via verified project session lookup; cap of 30 with count and
  hint; concise empty/error replies), `/model <provider/model>` (requires current trusted project
  and session mapping; blocks active runs; fetches the session and requires exact trusted project
  location; fetches the project catalog and requires an exact enabled `providerID`+`modelID` match;
  one `set_session_model` call with no automatic retry; static safe errors; no local model DB
  state), and updates `/help`, Telegram command menu, `/status` model line, and documentation.
  Loopback mock tests cover parser validation, adapter requests/responses/error scrubbing/no-retry,
  `/models` sorting/filtering/marker/cap/active-run/empty/error, `/model` success/unknown/disabled/
  blocks/location mismatch/API failures, and `/status` model online/none/unavailable/offline;
  workspace total 374 tests plus 1 doctest; schema remains v6 (no DB migration; model state lives
  in OpenCode), no new dependencies (`deny.toml` unchanged), no real network or secrets.
- Phase 3.4a trusted project and session context: `ghost-link-core` extends command parsing with
  argument-aware `/projects`, `/project <name>`, `/sessions`, and `/resume <session-id>` commands
  while keeping existing no-argument commands strict; optional bot suffixes and whitespace remain
  supported, project-name arguments reject path-like/traversal strings, session IDs are bounded
  safe path segments, malformed/unknown slash commands return content-free diagnostics with
  redacted `Debug` arguments, and argument validators are exported for adapters. `ghost-link-store`
  schema v6 adds `chat_state.project_name` via a stepwise v5→v6 migration preserving all existing
  rows, `get_project`/`set_project`/`set_project_and_clear_session` with bounded non-blank
  validation, and session/project updates that never clobber each other. `ghost-link-opencode` adds
  `SessionInfo` plus `list_sessions` (`GET /api/session` with exact URL-encoded trusted
  `directory`, bounded `limit`, `order=desc`, `parentID=null`) and `get_session`
  (`GET /api/session/{id}`), validates directories (non-root absolute UTF-8 without `..`), limits
  (1–50), and safe session-ID path segments across session endpoints, rejects empty/mismatched
  session responses, validates `create_session` location, and scrubs configured directories from
  API errors. `ghost-linkd` implements config-key-only `/projects`/`/project` (sorted trusted names,
  current marker, active-run block, atomic project switch clearing the session, same-project no-op,
  stale stored project repaired to the sorted default), selected-project `/new` and plain-text
  auto-create (`location.directory` from trusted config only), read-only `/sessions` (recent root
  sessions for the exact trusted project path, location filtering, sanitized/truncated titles,
  current marker, concise none/error replies), `/resume` (safe ID, active-run/active-target blocks,
  exact session-location match, fail-closed active verification, no prompt/retry), richer `/status`
  (backend health/version or offline, project name without path, session, active run, per-chat
  pending confirmation and active form counts, graceful store/backend errors), and updated `/help`
  plus Telegram command menu. No project names, paths, titles, or raw arguments are logged;
  loopback mock tests cover parsing, v6 migration/CRUD, list/get request/response/sanitization,
  project/session/resume flows, active-run blocks, status counts, and malformed commands;
  workspace total 359 tests plus 1 doctest (no real network or secrets; `deny.toml` unchanged; no
  new dependencies).
- Phase 3.2 OpenCode form and agent-question handling: `ghost-link-core` extends `CallbackAction`
  with compact form callbacks `fo:<key>:<index>` (option choice, canonical 0–9999 index) and
  `fc:<key>` (Cancel), all within the 64-byte callback-data limit with strict parsing, option-index
  validation, and `is_form` classification. `ghost-link-store` schema v5 adds a stepwise v4→v5
  migration preserving all existing inbox/chat-state/run/busy/permission/queue rows:
  `pending_actions` gains `form_id` with an index and a partial unique index for one active action
  per form, and the new `pending_forms` table stores session/chat/from bindings, title, fields JSON,
  current field index, accumulated answers JSON, status, timestamps, and the latest prompt message
  ID; new `form_choice` kind, redacted `Debug` for form title/fields/options/answers, and atomic
  `create/get/list`, option/text answer advancing, single-submission claims, Cancel/expiry/fail-safe
  claims, event invalidation, session invalidation, submission finalization, and message-ID
  updates. `ghost-linkd` handles `form.created`, `form.replied`, and `form.cancelled` for sessions
  with an active GhostLink run, deduplicates form IDs, renders the full form as escaped Telegram
  HTML with all fields/descriptions/options/free-text hints, sends long forms as
  `form-request-<short>.txt` before controls, and cancels fail-safe without answer buttons when
  document or controls delivery fails. Option fields use `fo:` buttons plus Cancel (`fc:`), advance
  sequentially across multi-field forms, and submit one complete `answer` map via `reply_form`;
  free-text answers route only when the current field allows custom input or has no options, while
  option-only text receives a reminder instead of creating a prompt or busy action. Cancel and TTL
  expiry call `cancel_form` once with no automatic retry; `form.replied`/`form.cancelled` events
  and run finalization clear local state/keyboards without backend replies; reconciliation resumes
  undelivered form prompts, expires persisted forms, and cleans interrupted submissions without
  resubmission. Free-text/form content is never logged and is cleared after settle/cancel/expiry.
  Loopback mock tests cover schema v5 migration, callback parsing, escaped rendering, long-form
  ordering and failures, multi-field option/text flows, option-only reminders, Cancel/expiry races,
  reply failures, settlement events, terminal cleanup, reconciliation, and poller admission;
  workspace total 339 tests plus 1 doctest (no real network or secrets; `deny.toml` unchanged;
  `serde` was added as an explicit `ghost-link-store` dependency already present in the workspace
  lockfile).

- Phase 3.1 OpenCode permission confirmations: `ghost-link-core` extends `CallbackAction` with
  `po:<key>` (Once), `pa:<key>` (Always preview), `pd:<key>` (Deny), `ya:<key>` (Confirm always), and
  `yn:<key>` (Deny confirmation), all within the 64-byte callback-data limit with strict parsing and
  `PermissionDecisionChoice` helpers. `ghost-link-store` schema v4 adds a stepwise v3→v4 migration
  preserving existing rows: `pending_actions` gains `message_id`, permission request/action
  context, JSON `resources`/`save` columns, request index, and a partial unique index for one active
  permission action per request ID; new `permission_choice` and `permission_always_confirm` kinds,
  kind-checked atomic takes, atomic expired-action-plus-session-sibling claims, invalidation by
  request/session, duplicate request detection, message-ID updates, and redacted `Debug` for
  permission resources/save. `ghost-link-tg` returns message IDs from keyboard sends, adds
  `send_formatted_message_with_keyboard`, and adds `edit_message_reply_markup` (empty inline
  keyboard, positive ID validation, accepts `true` or edited `Message`, token-safe errors).
  `ghost-linkd` handles `permission.asked`/`permission.replied` for sessions with an active run:
  escaped HTML shows action, directory, all resources/command, metadata, and `save[]`; content over
  3500 UTF-16 units is sent as a document before buttons (delivery failure denies fail-closed with
  no buttons); Once/Always/Deny callbacks are one-time, chat/from-bound, TTL-bounded, and
  kind-checked; Always opens a fresh confirmation showing the exact `save[]` rule before
  `reply_permission(always)`; Deny/reject sends one `reject`, invalidates session sibling permission
  actions, and removes stale keyboards best-effort via `editMessageReplyMarkup`; background expiry
  tasks atomically claim the expired action and siblings, send `reject` once, remove keyboards, and
  notify the chat; `permission.replied` events and reconciliation clean local actions/keyboards
  without duplicate decisions; terminal run finalization clears pending permission UI; form events
  are ignored safely until Phase 3.2. Loopback mock tests cover schema v4 migration, callback data,
  Telegram markup removal, Once/Always/Deny flows, sibling clearing, short-TTL expiry, duplicate
  and out-of-band reply events, reconcile expiry, long-content documents, and failed uploads;
  workspace total 319 tests plus 1 doctest (no real network or secrets; `deny.toml` unchanged;
  `serde_json` already in the workspace is now an explicit `ghost-link-store` dependency).

- Phase 2.4 Telegram output formatting, splitting, and document delivery: `ghost-link-tg` adds
  `send_formatted_message` (JSON `parse_mode` with non-empty/short validation) and multipart
  `sendDocument` uploads (validated simple filename, non-empty payload up to 50 MiB, caption up to
  1024 characters, optional `parse_mode`, `.md`/`.txt` MIME selection or octet-stream, token-safe
  errors, reqwest `multipart` feature). `ghost-linkd` adds a pure `format` module: a safe
  Markdown→Telegram HTML converter (escaped text/attributes, only `http`/`https` links, Telegram
  HTML tags only, language sanitization, generic image/table/footnote handling, latest compatible
  `pulldown-cmark` 0.13.6) and a UTF-16-aware `split_for_telegram` splitter (4000-unit safe budget,
  paragraph/line/space/hard boundaries, Unicode-scalar-safe, CRLF normalization, code fences closed
  and reopened with language and overhead inside the budget). Agent final answers are sent as
  formatted HTML chunks with plain fallback on Telegram 400 parse/entity rejection (no HTML retry),
  as `ghostlink-response.md` above 12,000 UTF-16 units with a short caption, and fall back to
  chunked delivery if the document upload fails; control/static replies remain plain. Loopback mock
  tests cover multipart raw requests, validation/sanitization, formatting/splitting edge cases, and
  dialogue delivery fallbacks; workspace total 290 tests plus 1 doctest (no real network, secrets,
  or live-host changes; `deny.toml` unchanged).

- Parallel Telegram reporting for the orchestrator: `scripts/telegram-report.py` sends plain-text
  reports through the Bot API using local agent-only secret files (or path environment overrides),
  splits messages into chunks of at most 4000 characters, supports `--dry-run`, and never prints
  tokens, chat IDs, request URLs, or response bodies; the new `telegram-report` agent skill, an
  `AGENTS.md` rule, and `.agents/README.md` entry require mirroring every TUI report to Telegram
  without secrets or hardcoded chat IDs.

- Initial repository bootstrap for GhostLink: MIT license, logo, badges, English public
  documentation (architecture, roadmap, security model, secrets handling, repository settings,
  contributing, security policy, code of conduct, support), and ADR scaffold with ADR-0001 for the
  repository workflow.
- GitHub collaboration setup: protected `main` and `v*` tag rulesets, pull request and issue
  templates, CODEOWNERS, Conventional Commit message template, repository labels, Dependabot for
  GitHub Actions, generated release-note categories, and repository security features (secret
  scanning, push protection, private vulnerability reporting, Dependabot alerts and security updates).
- CI baseline: repository hygiene, YAML/JSON syntax validation, Markdown lint, pinned gitleaks
  history scan, and Conventional Commit PR title validation.
- Local secret protection: `.gitignore`, `.env.example`, `.gitleaks.toml`, and a tracked pre-commit
  hook for staged secret patterns and forbidden files.
- Agent workspace: `AGENTS.md` orchestrator rules, seven skills under `.agents/skills/`, and
  `STATE.md` / `NEXT.md` state files.
- ADR-0003 (D1): build our own Rust daemon `ghost-linkd` with no adopt/fork of existing bots; borrow
  UX and design ideas only, based on a 2026-12-29 desk review of the candidate Telegram bots.
- ADR-0004 (D2): direct OpenCode V2 HTTP API backend through a thin own Rust adapter (HTTP + SSE);
  Open WebUI excluded; OpenCode 2.7.0 pinned for Phase 0.2–1.x; ACP documented only as a fallback.
- ADR-0005 (D3): outbound-only Telegram long polling as the message transport, with no Cloudflare
  Tunnel/Worker in the message path; optional heartbeat Worker remains Phase 5.
- Phase 0.2 OpenCode 2.7.0 API spike report and 36 sanitized fixtures under
  `docs/spikes/2026-12-29-opencode-v2.7.0-api/`: auth and JSON health, idempotent session/prompt
  calls, volatile SSE, permissions (`once`/`always`/`reject`, `opencode_api`, `external_directory`),
  Code Mode, forms, interrupt, and restart/reconciliation of the isolated v2.7.0 binary.
- Phase 1.1 Cargo workspace and Rust CI: workspace `resolver = "3"` with skeleton crates
  `ghost-link-core`, `ghost-link-tg`, `ghost-link-opencode`, `ghost-link-store`, and the
  `ghost-linkd` binary (latest stable Rust, edition 2024, `unsafe_code = "forbid"`, no external
  dependencies yet); committed `Cargo.lock` and `deny.toml` for cargo-deny 0.22.3; `Rust checks` CI
  job running `cargo fmt`, `cargo clippy -D warnings`, `cargo test`, and `cargo deny check` with
  cargo-deny 0.22.3 pinned in CI; weekly grouped Cargo Dependabot updates; the live `Protect main`
  ruleset now enforces `Rust checks` (five required status checks).
- Phase 1.1 fail-fast TOML configuration and redacted logging: strict configuration schema with
  unknown-field rejection and validation of the non-empty unique numeric Telegram allowlist,
  loopback-only HTTP(S) OpenCode URL (no credentials, query, fragment, or path), trusted absolute
  existing project directories, and positive timeouts with defaults (`15`/`300`/`300` seconds);
  `ghost-linkd` CLI with `--config` (`GHOSTLINK_CONFIG` fallback) and `--check-config`; structured
  `tracing` logs to stderr without ANSI, `RUST_LOG` filter with `info` fallback, and a safe
  loaded-config summary that omits IDs, project paths, raw URLs, and secrets; `Redacted<T>` helper
  whose `Debug`/`Display` always render `[REDACTED]`; unit and CLI tests covering validation,
  redaction, and fail-fast behavior; latest compatible `clap`, `serde`, `toml`, `thiserror`, `url`,
  `tracing`, and `tracing-subscriber` dependencies with `tempfile` as a dev-dependency; example
  `config/ghost-link.example.toml` and `docs/configuration.md`.
- Phase 1.2 sandbox templates and dev-sandbox verification: `deploy/opencode/opencode.json` (OpenCode
  2.7.0 baseline permissions including `*.env` and `*.env.*` read deny, `ask` on edit/shell,
  `git status *` allow, `git push *` deny, `external_directory`/`opencode_api`/`execute` deny; no
  secrets or provider config); `deploy/systemd/ghost-linkd.service` (`ghostlink` user, config,
  `StateDirectory`, `LoadCredential=` wiring for daemon secrets, hardening; Telegram token loading
  later landed in Phase 2.1b and OpenCode password loading remains pending);
  `deploy/systemd/opencode.service` (`agent` user, isolated HOME/XDG,
  `/usr/local/bin/opencode serve --hostname 127.0.0.1 --port 4096` without `--auto`, password via
  `LoadCredential=`, `InaccessiblePaths` for daemon paths, hardening); root-free
  `scripts/isolation-check.sh` bubblewrap dev smoke test; `docs/isolation.md` production isolation
  and provisioning/verification guide; `docs/isolation/2026-12-29-bubblewrap-sandbox.md` report
  (bubblewrap smoke test 9/9 and live OpenCode 2.7.0 baseline 15/15, including `execute` deny
  end-to-end and `opencode_api` deny). Gate G1 remains open pending target-host OS-user/ACL/systemd
  verification and credentials.
- Phase 2.1a Telegram Bot API adapter and ingress filter: pure `ghost-link-core` ingress module
  (`ChatKind`, `MessageUpdate`, `RejectReason`, `AcceptedUpdate`, `Admission`, `admit_update`, and
  strict `parse_command` for `/start`, `/help`, `/new`, `/status` with optional `@botname` suffix);
  allowlist by numeric `from.id` first, then private-chat check, before any command parsing, with
  no message text in rejection reasons and redacted message text in `Debug`. Thin `ghost-link-tg`
  Bot API client (`TelegramClient`) for `deleteWebhook`, `setMyCommands`, `getUpdates` (typed
  message and unsupported updates, optional `offset`, `timeout + 10s` HTTP timeout), and
  `sendMessage`, using latest compatible `reqwest` 0.13.5 (rustls, no OpenSSL), `serde`,
  `serde_json`, `thiserror`, and `url`; HTTPS or loopback-HTTP base URL validation with redirects
  disabled, token-redacted `Debug`, and sanitized errors that never include the bot token or
  request URL while preserving Telegram API `error_code`, `description`, and `retry_after`.
  14 new core ingress unit tests and 12 local mock-server integration tests in `ghost-link-tg`
  (no real Telegram calls); `deny.toml` license allowlist adds `CDLA-Permissive-2.0` for
  `webpki-root-certs` certificate data. The daemon polling loop, SQLite inbox, and single-instance
  lock landed in Phase 2.1b.
- Phase 2.1b SQLite inbox, single-instance lock, and Telegram polling loop (Phase 2.1 complete):
  `ghost-link-store` rusqlite 0.44.0 inbox with `PRAGMA user_version = 1` migration, unique
  `update_id`, `received`/`dispatching`/`done` statuses, strict transitions, duplicate
  `INSERT OR IGNORE` handling, `0600` database mode on Unix, and redacted `Debug`; `ghost-linkd`
  state-directory resolution (`--state-dir`/`GHOSTLINK_STATE_DIR`, systemd `STATE_DIRECTORY`, XDG,
  `$HOME`) with `0700` mode, `ghost-link.db` and `ghost-link.lock`, `fs4` 1.1.1 single-instance
  lock, Telegram token loading from `$CREDENTIALS_DIRECTORY/telegram_bot_token` (fallback
  `TELEGRAM_BOT_TOKEN`) into `Redacted<String>`, and a long-polling `Poller` that calls
  `deleteWebhook`/`setMyCommands`, writes accepted updates to the inbox before advancing the
  offset, suppresses duplicate `update_id` values, silently drops unauthorized/group/unsupported
  updates, and dispatches `/start`, `/help`, `/new`, `/status`, and plain text with honest stub
  replies while the OpenCode backend is not connected. Latest compatible dependencies added:
  `rusqlite` 0.44.0 (`bundled`), `tokio` 1.55.1, `fs4` 1.1.1, path dependencies on `ghost-link-tg`
  and `ghost-link-store`, plus dev `serde_json`; `deny.toml` unchanged. Tests cover store
  migrations/permissions/duplicates, lock contention/release, credential precedence/redaction,
  state-dir resolution, and poller request ordering against a loopback mock Bot API; no live
  Telegram token or network calls were used.
- Phase 2.2 OpenCode HTTP/SSE adapter and contract tests: thin `ghost-link-opencode` client with
  loopback-only HTTP(S) base URL validation, Basic auth (`opencode` + `Redacted` password),
  redirects disabled, sanitized errors/debug (no password, auth header, or URL), and a pinned
  OpenCode 2.7.0 JSON health check that rejects HTML/non-JSON 200 responses and version mismatches;
  typed session create, prompt (`delivery: queue|steer`, `resume`, client IDs, single attempt with
  no automatic retry/replay), interrupt, permission reply (`decision`), saved-permission list and
  delete, and form reply/cancel calls; manual incremental SSE parser (`SseParser`) and
  `EventStream` with comments/heartbeats, arbitrary chunk boundaries, multi-line data, and unknown
  event kinds; typed permission/form payload decoders and typed `OpencodeError`; 49 tests from the
  Phase 0.2 fixtures plus loopback mock HTTP/SSE servers (3 unit, 16 fixture contract, 26 mock, 4
  validation) using latest compatible `reqwest` 0.13.5, `serde` 1.0.230, `serde_json` 1.0.157,
  `thiserror` 2.0.27, `url` 2.5.9, and `base64` 0.23.1 with dev `tokio` 1.55.1; `deny.toml`
  unchanged. `ghost-linkd` is not wired to the adapter yet (Phase 2.3).
- Phase 2.3a core run state machine, schema v2 persistence, and OpenCode read methods:
  - `ghost-link-core::run`: pure `RunStatus`
    (`running`/`awaiting_input`/`done`/`failed`/`aborted`) with `is_active`/`is_terminal`,
    `can_transition_to`/`transition` (`running → awaiting_input|done|failed|aborted`,
    `awaiting_input → running|failed|aborted`, no self-transitions, no terminal revival),
    `RunTransitionError`, lowercase `as_str`/`Display`/`FromStr`/`TryFrom<&str>`;
    `BusyChoice`/`PromptAction`/`decide_prompt_action` (`StartNow` when no active run,
    `Queue`/`InterruptAndSend` for an explicit choice, `BusyChoiceRequired` when a prompt arrives
    during an active run without a choice); `DispatchState::{NotSent, Uncertain, Accepted}` where
    `automatic_retry_allowed` is true only for `NotSent`; 12 unit tests.
  - `ghost-link-store` schema v2 (`SCHEMA_VERSION = 2`) with stepwise in-place v1→v2 migration
    preserving existing inbox rows: `chat_state` (`chat_id` PK, nullable `session_id`, `updated_at`;
    `get_session`/`set_session`/`clear_session`, blank session IDs rejected with
    `StoreError::InvalidInput`) and `runs` (`id` autoincrement, `chat_id`, `session_id`, nullable
    client `prompt_message_id`, CHECK-constrained status, `created_at`/`updated_at`, partial unique
    index `runs_one_active_per_session` on `session_id` WHERE status IN
    (`running`,`awaiting_input`)); `RunRecord` with safe manual `Debug`, `active_run`, `get_run`,
    `create_run` (maps an existing or racing active run to `StoreError::ActiveRunExists`), and
    `transition_run` (validated by the core state machine; invalid transitions return
    `StoreError::InvalidRunTransition`, missing runs return `Ok(false)`, terminal runs never
    revive); 8 new store tests.
  - `ghost-link-opencode` read methods for reconciliation: `session_messages`
    (`GET /api/session/{id}/message`, parses the actual `{data, cursor}` response into typed
    `SessionMessage`/`MessageContent`/`MessageTime`/`MessageError`, rejects empty message IDs,
    ignores `cursor` for now), `SessionMessage::assistant_text`/`text` and `assistant_text` helper
    (concatenates assistant `content` text parts, ignores reasoning/tool parts, skips empty partial
    messages, and returns the newest non-empty reply from newest-first lists), and `active_sessions`
    (`GET /api/session/active`, parses `{data: {}}` idle and
    `{data: {"ses...": {"type": "running"}}}` maps into sorted IDs, rejects unsupported states).
    Both reads are single-attempt, Basic-authenticated, and sanitized; 8 new OpenCode tests (3
    fixture contract, 5 loopback mock; workspace total 180). Fixture/schema evidence:
    `messages-text.json`, `messages-permission-once.json`, `messages-form-reply.json`,
    `restart-reconcile.json`, `interrupt-events.json`, and OpenAPI `SessionMessagesResponse`,
    `Session.Message.Info` variants, and `SessionActive`. No new dependencies; `deny.toml`
    unchanged. `ghost-linkd` and `ghost-link-tg` were not changed and the daemon is still not
    wired to OpenCode.

- Phase 2.3b daemon dialogue wiring, SSE reconnect/reconciliation, and final delivery:
  OpenCode password loading in `ghost-linkd` from `$CREDENTIALS_DIRECTORY/opencode_password`
  (fallback `OPENCODE_PASSWORD`) into `Redacted<String>` with clean startup failure when missing or
  invalid, and `OpencodeClient` construction with the configured timeout; `/new` creates an OpenCode
  session with a client `ses_<uuid>` ID in the deterministic trusted project (first sorted
  `[projects]` entry until `/project` exists), stores `chat_state`, is blocked while the current
  session has an active run, and replies honestly on failure; plain text auto-creates a session when
  needed, enforces one active run per session (busy text reply, no inline buttons yet), creates a
  `running` run with a client `msg_<uuid>` prompt ID, sends exactly one `delivery: queue`,
  `resume: true` prompt, marks the run `failed` with an honest reply on prompt API error, and never
  replays automatically; `/start`/`/help` static texts updated; `/status` reports backend
  health/version or offline plus active run state and works when OpenCode is offline. Concurrent
  OpenCode SSE loop subscribes to `/api/event`, handles `session.execution.succeeded`, `.failed`,
  and `.interrupted`, fetches `session_messages` to deliver final assistant text (split at 4096
  characters at UTF-8 char boundaries) or concise failure/interruption notices, ignores unknown
  events, and reconciles active runs on every connect/reconnect via `active_sessions` and
  `session_messages` with bounded 1s–30s exponential backoff and jitter. Reconciliation verifies the
  newest user message ID against the run's prompt ID (older turns are never reused) and never calls
  `prompt`. Added `Store::active_runs`, `uuid` 1.30.0, and loopback mock Telegram/OpenCode test
  suites covering `/new`, prompts, busy handling, prompt failures, duplicate updates, SSE events,
  disconnect/reconnect, restart-like reconciliation, chunked final delivery, and backoff/jitter;
  workspace total 222 tests (no real network or credentials; `deny.toml` unchanged).

- Target-host Gate G1 isolation verification (2026-12-29): created real `ghostlink`/`agent` system
  OS users and verified ownership/modes/ACLs, root-only credential files, and a synthetic
  owner-owned project with scoped ACLs; fixed `deploy/systemd/opencode.service` to use
  `XDG_CONFIG_HOME=/etc` (OpenCode resolves `$XDG_CONFIG_HOME/opencode` to `/etc/opencode` and reads
  `/etc/opencode/opencode.json` without `EROFS` under read-only `/etc`); verified the fixed unit
  without a drop-in (20/20 systemd/runtime checks, `/api/info` 401/200 v2.7.0, `/api/agent` 10
  baseline rules appended with 27 rules total, 16/16 live tool-call checks), 42/42 OS isolation read
  tests, `LoadCredential=` delivery via a transient `ghostlink` unit, worktree rollback, and 27/27
  cleanup checks with ports closed and the unrelated service untouched. Sanitized evidence is in
  `docs/isolation/2026-12-29-target-host-verification.md`; **Gate G1 isolation is closed**. Phase 1.3
  live `ghost-linkd.service` start with a real test bot token and replacement of the test-only mock
  provider/placeholder credentials remain pending.
- Phase 1.3 live bot verification and Phase 1 completion (2026-12-29): on the target host, the real
  test bot token was installed root-only and delivered via `LoadCredential=`, the owner's numeric
  Telegram user ID allowlist was configured, `ghost-linkd` was rebuilt/installed from main `a7d4073`
  (Phase 2.3b), and the fixed `opencode.service`/`ghost-linkd.service` were manually started (units
  remain disabled at boot) against OpenCode 2.7.0 and a test-only mock provider (`mockmock/mock-model`
  on `127.0.0.1:14099`; the unrelated service on port `49374` was untouched). Real Telegram
  `/start`, `/new`, and `/status` (`connected`, version 2.7.0) replies and a plain-text prompt →
  `MOCK_LIVE_REPLY: mock provider online on target host` were verified; logs and SQLite state
  confirmed the daemon active (`NRestarts=0`), inbox/runs completed, and no active run. Phase 1 is
  complete and Gate G1 remains closed; the test-only mock provider/test credentials must be replaced
  before production, unit enablement is a separate decision, and no secrets or numeric IDs are
  recorded.
- Phase 2.3c busy-session inline controls, callback admission, one-time pending actions, local
  queued prompts, and `/cancel` (`/stop`):
  - `ghost-link-tg`: parses `callback_query` updates into typed `CallbackQueryUpdate` (missing
    callback id becomes `Unsupported` without failing the poll batch; missing sender is carried as
    `None` for ingress rejection), adds `send_message_with_keyboard` with `InlineButton` and
    `reply_markup.inline_keyboard` serialization plus 1–64 byte callback-data validation, and adds
    `answer_callback_query` requiring boolean `true`; removes no existing `sendMessage` behavior,
    adds sanitized `InvalidRequest`, and registers `/cancel` in the default command menu.
  - `ghost-link-core::ingress`: adds independent `admit_callback` (numeric `from.id` allowlist
    first, then private chat/chat id, then compact `q:<key>` / `x:<key>` data with a 16–32 character
    lowercase hex key and 64-byte maximum), `CallbackAction` builder/parser, `AcceptedCallback` with
    redacted `Debug`, and `Command::Cancel` parsing `/cancel` and `/stop` (optional `@botname`, no
    arguments; canonical `as_str()` is `/cancel`).
  - `ghost-link-store` schema v3 (`SCHEMA_VERSION = 3`) with stepwise in-place v1/v2→v3 migrations
    preserving existing rows: `pending_actions` (atomic one-time `take_pending_action` bound to
    `from_id` and `chat_id`; valid while `expires_at > now`; wrong user/chat and used keys return
    `NotFoundOrUnauthorized` without mutation; expired returns `Expired` without consuming; redacted
    `Debug`) and `queued_prompts` (priority descending then FIFO id, atomic claim/delete
    `dequeue_next_prompt`, `clear_queued_prompts`, count/list, validation and redacted `Debug`).
  - `ghost-linkd`: `Dialogue::new` now takes `confirmation_ttl_secs`; busy prompts store a
    `busy_choice` pending action and send Queue / Interrupt-and-send buttons with `q:<key>` /
    `x:<key>` callback data, never starting a second run; the poller rejects invalid callbacks
    silently, handles admitted callbacks and only then advances the offset, and deliberately does
    not insert callbacks into `inbox`; Queue enqueues priority 0, Interrupt-and-send enqueues
    priority 1 and requests OpenCode interrupt (`resume=false`), waiting for the old run's terminal
    event/reconciliation before the queued prompt starts; after terminal runs (SSE or reconcile) the
    next queued prompt is atomically dequeued and sent once with its reserved `msg_<uuid>` client id
    and `delivery: queue`, `resume: true`; a queued prompt API failure marks the run failed, notifies
    the user, is never retried, and stops the chain leaving remaining prompts queued; `/cancel`
    (`/stop`) interrupts an active run and clears the queue on success, is a no-op reply without an
    active run, and leaves state unchanged on interrupt failure; callback answers are best-effort
    and sanitized; help text and `/cancel` command registration updated. Loopback mock tests cover
    busy buttons/pending TTL, queue and interrupt-and-send sequencing, double-click/redelivery,
    wrong-user/expired/unknown callbacks, cancel success/failure, concurrent finalize/start
    idempotence, reconcile continuation, and queued prompt failure; workspace total 265 tests plus
    1 doctest (no real network or secrets; `deny.toml` unchanged).
  - Updated `README.md`, `docs/architecture.md`, `docs/configuration.md`, `docs/roadmap.md`,
    `STATE.md`, `NEXT.md`, and `CHANGELOG.md` for Phase 2.3c: Phase 2.3 dialogue control is
    complete, Phase 2.4/3.1 output and permission confirmations are next, and production caveats
    (mock provider, disabled units, test credential rotation decision, unredeployed live stack)
    remain.

### Changed

- Forbidden unapproved model switching and recorded P0.1 media-release status (2027-01-02, Issue
  #103): added a prominent Russian section to `AGENTS.md` strictly forbidding any model switch
  without explicit prior owner approval across OpenCode TUI/config, GhostLink (`/model`,
  `/variant`, `[voice] transcription_model`), configs, CLI, API, local TUI bridge,
  tests/probes, and defaults/automatic fallbacks, requiring the agent to ask first with
  rationale, proposed provider/model, expected requests/tokens/cost and risks, treating the
  owner-selected model as fixed, and stopping/reverting/reporting on violation. Updated
  `STATE.md`/`NEXT.md` to record P0.1 deployment/live verification on release `f5d64a4` (schema
  v9; albums and PDF live-verified — album of 2 images, PDF 622 bytes extracted to 47 chars,
  outbox delivered; voice live gate not completed and postponed by owner — config reverted to
  pre-media without `[voice]`, voice disabled, local TUI bridge active; `opencode.service`
  enabled+active, `ghost-linkd.service` disabled/inactive) and next steps (ADR-0007
  single-poller plan, P0.3 flaky SSE, P1.1 schema v10 after ADR), noting the detailed P0.1
  report remains for a follow-up docs PR (#102). Docs-only; no code/script/config/unit/host
  changes.

- Verified target-host `SuccessExitStatus=143` apply and clean stop/start (2026-12-31, Issue #82):
  the installed `/etc/systemd/system/opencode.service` was updated with `SuccessExitStatus=143`
  (root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`);
  `systemd-analyze verify` passed; `systemctl stop opencode.service` resulted
  `ActiveState=inactive`/`Result=success`/`ExecMainStatus=143` without `failed`/`reset-failed`;
  `systemctl start opencode.service` returned `active`/`Result=success` and remained `enabled`;
  unauthenticated `http://127.0.0.1:4096/api/info` returned HTTP 401; final state was
  `opencode.service` active+enabled, `ghost-linkd.service` inactive+disabled (hybrid manual), and
  the local bridge active. This closes the Issue #80 systemd follow-ups; the `systemd-inhibit`
  honest-denial policy remains accepted, Issue #33 is the next priority, optional Phase 5 stays
  optional/not implemented, and no code, unit templates, scripts, credentials, or host state
  changed in this docs PR.

- Closed systemd follow-ups and reprioritized next work (2026-12-31, Issue #80): accepted the
  `systemd-inhibit` honest-denial policy under the hardened service user (`exit_code=Some(1)`, no
  sleep lock, runs unaffected, unit hardening unchanged; no broad polkit exception; a future
  narrow polkit change would require security review and live verification), prioritized Issue #33
  image attachments (GhostLink daemon and owner's local TUI bridge) next ahead of optional
  Phase 5, kept hybrid manual `ghost-linkd`, and synchronized current status/follow-up wording
  across `README.md`, `docs/README.md`, `docs/isolation.md`, `docs/configuration.md`,
  `docs/security.md`, `docs/runbook.md`, `docs/roadmap.md`, `docs/architecture.md`, production
  reports, `STATE.md`, and `NEXT.md`. No Rust code, tests, scripts, credentials, local bridge, or
  host state changed.

- Updated current-status documentation for the completed 2026-12-31 final production validation
  and `ProtectHome=read-only` unit sync (Issue #78): linked the new validation report from
  `README.md`, `docs/README.md`, and `docs/isolation.md`; replaced stale current claims that the
  host runs the `03df7c2` binary or that the bounded real-provider validation window remains
  pending with deployed `53d9304`, the `ProtectHome=read-only` nuance (`/home` non-writable, OS
  permissions/ACLs protecting owner home/SSH/non-trusted files, all other hardening unchanged),
  completed real-provider `/variant`, prompt, and permission validation, final hybrid/bridge
  state, and explicit remaining follow-ups across
  `docs/isolation/2026-12-31-production-configuration.md`, `docs/isolation.md`,
  `docs/configuration.md`, `docs/security.md`, `docs/runbook.md`, `docs/architecture.md`,
  `docs/roadmap.md`, `README.md`, `docs/README.md`, `STATE.md`, `NEXT.md`, and `CHANGELOG.md`. No
  Rust code, scripts, credentials, or host state changed; historical phase entries remain as
  history.

- Updated current-status documentation for the applied 2026-12-31 production configuration
  (Issue #74): replaced stale current claims that the mock provider remains or both units are
  disabled with the OpenCode Go provider/model (`opencode-go/deepseek-v4.1-flash`, mock removed,
  10-rule baseline unchanged), hybrid enablement (`opencode.service` enabled/active;
  `ghost-linkd.service` disabled/inactive/manual with the local Telegram TUI bridge owning the bot
  by default), 8 trusted projects with ACLs and scoped `safe.directory` entries, credential-storage
  nuance (bot token/password root-only; provider OAuth agent-owned `0600`), and remaining
  real-provider validation, `SuccessExitStatus=143`, and `systemd-inhibit` policy follow-ups across
  `README.md`, `docs/README.md`, `docs/runbook.md`, `docs/secrets.md`, `docs/configuration.md`,
  `docs/isolation.md`, `docs/architecture.md`, `docs/roadmap.md`, `STATE.md`, `NEXT.md`, and
  `CHANGELOG.md`. Historical phase entries remain as history. No runtime or security-invariant
  changes.

- Updated `README.md`, `docs/roadmap.md`, `docs/isolation.md`, `docs/configuration.md`,
  `docs/architecture.md`, `STATE.md`, `NEXT.md`, and `CHANGELOG.md` to record completed Gate G4
  live verification (2026-12-31): current status/state docs now point to the Gate G4 live smoke
  report and list the remaining production-readiness decisions and optional follow-ups instead of
  pending Gate G4 checks. Historical phase entries remain as history. No runtime, unit, asset, or
  security-invariant changes.

- Updated `README.md`, `docs/roadmap.md`, `docs/isolation.md`, `docs/configuration.md`, `STATE.md`,
  `NEXT.md`, and `CHANGELOG.md` for the 2026-12-30 Phase 4 live redeploy: current-state claims now
  record main `03df7c2`, schema v8, the installed units, and the passed non-interactive Gate G4
  technical smoke, while keeping historical Phase 3.4/earlier entries as history and listing the
  remaining Gate G4 live checks and production-readiness decisions. No runtime or security-invariant
  changes.

- Updated `README.md`, `docs/README.md`, `docs/roadmap.md`, `docs/isolation.md`, `STATE.md`, and
  `NEXT.md` to reflect the completed Phase 3.4 live redeploy (`33445d4`, schema v6 startup smoke
  with mock provider; temporary stack stopped; units disabled) and remaining production-readiness
  items (interactive owner-driven live Telegram smoke of permissions/forms/context/models, real
  provider replacement, credentials/rotation and unit enablement decisions, and the cold-start
  `/models` warm-up limitation), replacing stale "earlier build"/redeploy-pending statements. No
  runtime, deploy, or security-invariant changes.

- `/status` now includes a `Model:` line for the current session (`providerID/modelID` with
  optional `#variant`, `none` when no session/model is reported, or `unavailable` when OpenCode is
  offline, session/model lookup fails, or the reported model is invalid) while keeping backend,
  project, session, active-run, and pending confirmation/form lines intact. `/help` and the
  Telegram `setMyCommands` menu now list `/models` and `/model`.

- Phase 3.4a updates `/status` to include the current project name (never a path), current session,
  active run, and pending confirmation/form counts alongside backend health/version or offline,
  updates `/help` and the Telegram command menu with the new work-context commands, updates `/new`
  and plain-text auto-create to use the selected trusted project instead of a hardcoded first
  project, and migrates SQLite state to schema v6. `README.md`, `docs/roadmap.md`,
  `docs/architecture.md`, `docs/security.md`, and `docs/configuration.md` document trusted
  project/session context, exact-path session verification, and Phase 3.4b (`/models`/`/model` and
  model line) as next.

- Phase 3.2 documentation and state: README, roadmap, architecture, security model,
  STATE/NEXT/CHANGELOG, and `/help` describe form/question handling (option buttons, free text,
  multi-field durable state, Cancel, TTL expiry, settlement events, and schema v5); Phase 3.2 is
  done, Phase 3.3 native Stop support remains pending, and Phase 3.4 work context
  (`/projects`/`/project`, `/sessions`/`/resume`, `/models`/`/model`, richer `/status`) is next.
  Live redeploy/production caveats and Issue #33 backlog remain open.

- Phase 3.1 documentation and state: roadmap/README/STATE/NEXT/CHANGELOG updated for permission
  confirmations, schema v4, and the next Phase 3.2–3.4 forms/questions and work-context step; live
  redeploy/production caveats and Issue #33 backlog remain open.

- Updated `README.md`, `docs/architecture.md`, `docs/roadmap.md`, `STATE.md`, `NEXT.md`, and
  `CHANGELOG.md` for Phase 2.4: safe Markdown→HTML output, code-fence-preserving UTF-16 splitting,
  and document delivery for long answers are complete and mock-tested; Phase 3.1 permission
  confirmations and stale keyboard cleanup are next, while the live target-host runtime still
  awaits redeploy and production caveats remain.
- Adopted ADR-0002: D4 selects Rust with the latest stable toolchain (currently 1.101.0) and edition
  (currently 2024), plus a freshness policy for the latest compatible dependencies and tools with
  explicit documented compatibility exceptions.
- Added `rust-toolchain.toml` selecting the `stable` channel with the `clippy` and `rustfmt`
  components and the `minimal` profile.
- Updated CI Markdown lint to Node.js 26 LTS.
- Accepted D1–D3 (ADR-0003 to ADR-0005) and updated the ADR index, architecture, security model,
  roadmap, contributing guide, README, and project state; no planning decision remains open, and the
  next ADR number is 0006.
- Pinned OpenCode 2.7.0 as the target and verified it in the Phase 0.2 spike with an isolated
  binary; the pre-existing local CLI 2.6.7 and its state were left untouched.
- Closed Gate G0 and Phase 0 (2026-12-29); updated the security model with the OpenCode 2.7.0
  permission baseline (`opencode_api` live-verified; `execute` deny via the documented Code Mode
  gate; `external_directory` shell caveat; `reject` semantics), and updated architecture, ADR-0004
  addendum, roadmap, README, and project state.
- Updated repository settings, contributing guide, roadmap, architecture, README, agent PR skill,
  ruleset payload and live `Protect main` ruleset, and project state for the Cargo workspace and the
  fifth required check (`Rust checks`).
- Updated `README.md`, `docs/README.md`, `docs/secrets.md`, `docs/roadmap.md`, `.env.example`,
  `scripts/check-repo.sh`, `STATE.md`, and `NEXT.md` for the Phase 1.1 configuration and logging
  completion; Phase 1.2 (agent sandbox and isolation checks) is next.
- Updated the OpenCode permission baseline in `docs/security.md` with `*.env.*` deny and dev-sandbox
  verification notes; aligned `docs/secrets.md` credential paths with the `credentials/`
  subdirectories and systemd unit templates; updated `docs/roadmap.md`, `README.md`,
  `docs/README.md`, `CONTRIBUTING.md`, `scripts/check-repo.sh`, `STATE.md`, `NEXT.md` for Phase 1.2;
  Phase 1.2 dev sandbox is complete, while target-host OS-user/ACL/systemd verification and Gate G1
  remain pending, and Phase 2.1 is the next code step.
- Updated roadmap, README, STATE, NEXT, and CHANGELOG for Phase 2.1a: Telegram Bot API adapter and
  ingress filter are done, Phase 2.1b (SQLite inbox, single-instance lock, polling loop, dispatch)
  is next, and Gate G1 / Phase 1.3 still await target-host access.
- Updated configuration, secrets, isolation, architecture, roadmap, README, service-unit comments,
  STATE, NEXT, and CHANGELOG for Phase 2.1b: the daemon now runs the Telegram long-polling loop
  with SQLite inbox and single-instance lock, loads the Telegram token from the systemd credential
  directory or local environment, and returns stub replies until the OpenCode adapter lands in
  Phase 2.2/2.3; Gate G1 and Phase 1.3 target-host verification remain pending.
- Updated roadmap, README, architecture, STATE, NEXT, and CHANGELOG for Phase 2.2: the OpenCode
  HTTP/SSE adapter and contract tests are complete and mock/fixture-tested; Phase 2.3 (core run
  state machine and daemon wiring) is next, the daemon still returns stub replies, and Gate G1 /
  Phase 1.3 target-host verification remain pending.
- Updated roadmap, README, `docs/architecture.md` §6, STATE, NEXT, and CHANGELOG for Phase 2.3a:
  the core run state machine, schema v2 `chat_state`/`runs` persistence, and OpenCode read methods
  for reconciliation are complete and mock/fixture-tested; Phase 2.3b daemon wiring (commands,
  prompts, SSE reconnect/reconcile, busy UX) is next, the daemon still returns stub replies, and
  Gate G1 / Phase 1.3 target-host verification remain pending.
- Updated roadmap, README, architecture, configuration, secrets, isolation (targeted credential and
  daemon status wording), `.env.example`, systemd unit comments, STATE, NEXT, and CHANGELOG for
  Phase 2.3b: the daemon now reads the OpenCode password and runs basic Telegram↔OpenCode dialogue
  with SSE reconnect/reconciliation and final delivery (mock-tested); Phase 2.3c (busy buttons,
  callbacks, `/cancel`) is next, and Gate G1 / Phase 1.3 target-host verification remain pending.
- Updated `docs/isolation.md`, `docs/security.md`, `docs/README.md`, `README.md`, `docs/roadmap.md`,
  `STATE.md`, `NEXT.md`, and `CHANGELOG.md` for the target-host Gate G1 verification: documented
  `XDG_CONFIG_HOME=/etc` and `/etc/opencode/opencode.json` resolution, scoped git `safe.directory`
  for `agent` on owner-owned projects, `.git/index` ownership drift, `.env`/`.env.*` OS-ACL
  readability caveat, mock provider and disabled-unit notes, Gate G1 closure, and pending Phase 1.3
  live token/daemon items.
- Updated `docs/isolation/2026-12-29-target-host-verification.md`, `docs/isolation.md`,
  `docs/roadmap.md`, `docs/security.md`, `README.md`, `STATE.md`, `NEXT.md`, and `CHANGELOG.md` for
  Phase 1.3 live verification: recorded the real Telegram run with a test bot token and mock OpenCode
  provider, marked Phase 1 complete, and kept production caveats (replace mock provider, unit
  enablement decision, test credential retention/rotation).
- Updated `README.md`, `docs/architecture.md`, `docs/configuration.md`, `docs/roadmap.md`,
  `STATE.md`, `NEXT.md`, and `CHANGELOG.md` for Phase 2.3c: schema v3 persistence, busy-session
  Queue / Interrupt-and-send buttons, callback admission and one-time pending actions, local queued
  prompts, `/cancel` (`/stop`), and the next steps (Phase 2.4/3.1 output and permission
  confirmations, production readiness, live redeploy).
- README cover and GitHub social preview assets: added `assets/ghostlink-cover.webp` (1672×941
  optimized WebP shown as a centered full-width banner at the top of `README.md`) and
  `assets/social-preview.jpg` (1280×640 optimized JPEG for GitHub's social preview, which must be
  uploaded manually in repository settings).

### Fixed

- Stabilized the flaky SSE reconnect pending-answer test (2027-01-02, Issue #107): the
  `events::tests::sse_disconnect_and_reconnect_reconciles_and_delivers_pending_answer_once`
  test now waits for the first connection's `/api/session/active` reconciliation query before
  marking the mock backend run finished, preventing the test from finalizing on the first
  connection and asserting a second reconnect that had not happened yet. Production SSE,
  reconciliation, and outbox behavior is unchanged; the test still verifies one prompt, two
  event-stream connections, one messages fetch, and one delivered final answer. Since the fix is
  test-only, no runtime/config/host changes; 200 parallel and 100 sequential repetitions passed.
- `scripts/check-config.py` now skips non-YAML/JSON tracked files before UTF-8 decoding, so
  tracked binary assets such as the README cover and social preview no longer fail configuration
  validation.
- `deploy/systemd/opencode.service` now sets `XDG_CONFIG_HOME=/etc` instead of `/etc/opencode`:
  OpenCode 2.7.0 appends `/opencode` to `XDG_CONFIG_HOME`, so the old value made it attempt
  `mkdir /etc/opencode/opencode` and fail with `EROFS` under `ProtectSystem=full`. The new value
  keeps `/etc` read-only and makes OpenCode read `/etc/opencode/opencode.json`; the unit comment
  documents the resolution.
