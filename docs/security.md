# Security model

> **Status:** target design, pre-alpha. These requirements are binding for every implementation PR.
> A change that weakens an invariant needs an accepted ADR and explicit maintainer approval.
> Report vulnerabilities privately as described in [`SECURITY.md`](../SECURITY.md).

## 1. Security objectives

1. Only explicitly allowlisted Telegram users can command the agent.
2. The agent cannot read the bot token, daemon credentials, `~/.ssh`, or files outside its allowed
   projects, even if a model is tricked by prompt injection.
3. No privileged action (file edit, shell command, push, destructive operation) happens without an
   explicit, current confirmation that shows what is being approved.
4. Crashes, timeouts, sleep, and duplicate deliveries never silently replay a prompt or an action.
5. Credentials never enter Git history, logs, Telegram messages, fixtures, or CI artifacts.

## 2. Assets

| Asset | Why it matters |
| --- | --- |
| Telegram bot token | Full control of the bot; can read updates and send messages as the bot. |
| OpenCode server password | Grants access to an agent that can edit files and run shell commands. |
| Host projects and files | Source code, uncommitted work, and possibly unrelated private data. |
| Host secrets (`~/.ssh`, browser profiles, env files) | Must stay unreachable from the agent user. |
| Control over privileged actions | Approving a command is equivalent to running it locally. |
| SQLite state | Chat/session mappings, pending actions, and message text needed for delivery. |
| Optional heartbeat secret | Allows posting heartbeats to the Cloudflare Worker; prevents forged silence or spoofed liveness. |

## 3. Trust boundaries

```text
Untrusted network input
Telegram servers ──Bot API over HTTPS──▶ ghost-linkd  [service OS user]
                                              │
                                              │ 127.0.0.1 + HTTP Basic auth
                                              ▼
                                      opencode serve  [agent OS user]
                                              │
                                              ▼
                                  allowed projects + OS permissions
```

- **Telegram → daemon.** Telegram authenticates the bot API channel, but anyone who finds the bot
  can send updates. Authorization is GhostLink's numeric `from.id` allowlist. Private chats only.
- **Daemon → OpenCode.** Loopback only, protected with HTTP Basic auth. OpenCode is privileged.
- **Agent OS user → host.** The agent is treated as an untrusted workload. The OS user, ACLs, or a
  container form the real boundary; model instructions and prompt-level rules do not.
- **Repository/web content → model context.** Any file or web page the agent reads is untrusted and
  may contain prompt injection.
- **CI/GitHub → repository.** `main` only changes through reviewed, CI-verified pull requests;
  workflows use least-privilege tokens and pinned actions.

## 4. Invariants

| ID | Invariant | How compliance is shown |
| --- | --- | --- |
| **I1** | **Allowlist by numeric `from.id` is mandatory.** Unknown users are discarded before command parsing or any agent action; they receive no reply. Native draft-stop updates have no `from.id`, so they are authorized against the same numeric allowlist using the strictly private numeric `chat.id` (the user ID in a private chat); strangers, groups, and channels are dropped silently. | Unit test with unknown user; logs contain no text; no backend call; stopped-generation admission tests for stranger/group/channel/missing/malformed fields. |
| **I2** | **Only personal chats are served.** Group, supergroup, and channel updates are dropped, including native draft-stop updates whose chat type is not strictly private. | Unit/contract test with group chat update and stopped-generation non-private admission tests. |
| **I3** | **Daemon and agent run as different OS users.** The agent cannot read the bot token, daemon database, `~/.ssh`, or files outside allowed projects. | `isolation-check` evidence on the target host, not just unit files. |
| **I4** | **No `--auto` for OpenCode.** Edits and shell commands use `ask`; dangerous operations are denied by rules; confirmation happens in Telegram. | Effective OpenCode rules tested with real permission events. |
| **I5** | **One active run per session.** New text during a run offers Queue or Interrupt and send. | State-machine tests and backend call assertions. |
| **I6** | **A prompt is never replayed automatically after a failure.** Uncertain dispatch (`dispatching`) is resolved by asking the user. | Crash/timeout recovery test; no second prompt call without confirmation. |
| **I7** | **Confirmation buttons are one-time, bound to `from.id`, and expire by TTL.** A user cannot confirm what was not shown in full. | Callback tests: wrong user, double click, expired key, full command/Always rule, document delivery before buttons; startup/reconnect reconciliation tests: server-pending full UI recovery, stale local action/form cleanup without backend decisions, fail-safe list-query errors, and no duplicate UI/decisions. |
| **I8** | **Projects and models come only from trusted configuration and the project-scoped catalog.** User-supplied paths are never accepted; `/project` accepts only exact trusted `[projects]` config keys (rejecting path-like/unknown values), `/new`/auto-create use only the configured project directory, `/sessions` queries it by exact path, and `/resume` requires the fetched session's `location.directory` to match it exactly. `/models` and `/model` query only the current trusted project directory (location-scoped), `/model` accepts only strictly validated `provider/model` syntax, verifies the current session's exact trusted location, and requires an exact enabled catalog match before one `POST /api/session/{id}/model`; disabled/unknown/other-project models and raw paths/URLs are refused. | Parser/dialogue tests with `/project ../../etc`, `/project /etc`, unknown names, wrong/missing-location resume targets, schema v6 project selection, model argument validation (`/model /etc/passwd`, `/model http://...`, traversal/query/control chars), unknown/disabled/wrong-location session selection, exact query `location[directory]`, and no-backend-call assertions. |
| **I9** | **Eligible admitted messages are written to inbox before acknowledgement; duplicate `update_id` values are ignored without consuming rate-limit tokens; updates dropped by I15 are the explicit ADR-0007 exception.** Normal rate-limit-admitted messages are inserted into `inbox` before their Telegram offset is acknowledged, and duplicate `update_id` values are acknowledged/ignored without modifying the inbox row or consuming rate-limit tokens. As the accepted ADR-0007/I15 exception, updates dropped by ingress rate limiting after allowlist/private admission (messages or album items) are acknowledged to advance the offset without writing an inbox row and without parsing, backend calls, pending-action consumption, queued changes, or actions. When webhooks are used (alternative branch), HTTP 200 is returned only after the inbox write for non-dropped updates. | Persistence-order and duplicate-update tests; I15 rate-limit drop tests asserting offset advancement with no inbox row and duplicate updates not consuming tokens. |
| **I10** | **Secrets are delivered by environment or systemd `LoadCredential=` and never stored in the repository or logs.** | `gitleaks`, secret scanning, log review, `docs/secrets.md` checklist. |
| **I11** | **Logs contain identifiers and statuses only.** No message text, prompts, token values, or raw update payloads at default level. | Log-field review and redaction tests. |
| **I12** | **Stale updates are not executed silently.** Admitted messages whose `message.date` is older than `timeouts.stale_message_secs` require a one-time TTL Send anyway / Discard confirmation showing the full original message (document before buttons when long); confirmed messages execute once through the normal fresh path, while expired/wrong-user/group/replayed callbacks never execute. After a successful poll following an offline gap strictly over 24 hours, the bot reports the gap once per incident through the durable outbox to allowlisted private chats; first start, <=24-hour gaps, and failed polls do not report. | Core freshness boundary and stale callback parser tests; store schema v9/stale-action tests; loopback mock tests for stale commands/plain text/long documents/failures/TTL/wrong user/expiry/reconcile/restart/duplicate updates, and gap first-start/boundaries/failed polls/outbox recipients/dedupe/restart/clock skew/stale-after-gap. |
| **I13** | **Incoming media attachments (images, image albums, single PDF documents, and single voice messages) are untrusted, bounded input.** Only allowlisted private-chat messages may supply one photo or one JPEG/PNG/WebP image document, a Telegram media-group album of 1–10 such image items (`media_group_id` bounded ASCII 1–128, ordered by `message_id` ascending with `update_id` fallback), one non-album `application/pdf` document (exact trimmed/case-normalized MIME, bounded `file_id`, optional sanitized filename, optional positive `file_size` up to 1 GiB metadata with >10 MiB retained for pre-download refusal), or one non-album Telegram `voice` message (bounded `file_id`, fixed MIME `audio/ogg`, optional positive `file_size` up to 1 GiB metadata with >10 MiB retained for pre-download refusal, duration 1–300 s, no filename; `audio` music files and voice/PDF in albums remain unsupported). Metadata is validated and bounded; unsupported/non-image/non-PDF/malformed items, PDF in a media group, and >10-item albums become typed refusal markers and cause an atomic polite refusal of the whole album, and no download happens before admission or before fresh/confirmed/queued dispatch. Album items are collected in memory with 750 ms idle debounce / 3 s maximum wait, flush at 10 items or before a same-chat non-album message, use a 1 s pending poll timeout, insert every rate-limit-admitted item into `inbox` before offset acknowledgement (items dropped by I15 are acknowledged without inbox rows), ignore duplicate `update_id` values without consuming rate-limit tokens, and never auto-dispatch or replay uncertain rows after crash/restart. Downloads use validated relative paths, disabled redirects, a 30 s timeout, a hard 10 MiB per-image/PDF/voice streaming cap, a 30 MiB total decoded album cap, zero-byte rejection, and magic validation matching the declared MIME/PDF `%PDF-` prefix/voice `OggS` plus `OpusHead` within the first 64 bytes; unknown/mismatched/oversized content, download failures, and any album item failure refuse politely with no OpenCode call/run or automatic retry. Validated PDF bytes are extracted locally with fixed binary `pdftotext`, fixed argv (`-q -enc UTF-8 -f 1 -l 101 <private-temp-file> -` bounded page probe), no shell, cleared environment plus minimal `PATH`, null stdin/stderr, a 10 s timeout with kill+reap, a 1 MiB raw stdout read cap, form-feed page splitting that keeps only the first 100 pages and detects an extra/empty 101st page, UTF-8-boundary 100,000-character output cap with a single fixed truncation marker, control stripping, empty/timeout/non-zero/missing-binary/I/O failure static refusals, and a unique service-private `0600` temporary file removed on every success/error/drop path. Raw PDF is never passed to OpenCode as files; validated images use only transient inline data URLs; PDF extracted text exists only transiently in the prompt text with a fixed delimiter section (never SQLite/logs/Debug). Schema remains v9 with no SQL migration (`attachment_json` backward-compatible v2 JSON list `version:2`, `attachments`, kinds `image`/`pdf`/`voice` with optional bounded `duration_secs` only for voice, legacy v9 single-image object decoded as one-item list; corrupt/unknown/base64/data-URL/over-limit/mixed-PDF-or-voice metadata rejected). Logs contain only identifiers, static kinds/statuses, MIME types, counts, byte counts, character counts, and truncation flags — never `file_id`, filename, caption, extracted text, PDF/image bytes, base64, token, URL, or error descriptions; `Debug` redacts metadata/prompts. Image/album/PDF/voice messages never execute slash commands and bypass free-text form routing; stale/busy/queued paths preserve only safe metadata plus caption (no transcript) and download/extract/transcribe only at dispatch. | Core attachment/album/PDF bounds/magic/Debug tests; store schema v9 legacy+v2 list/PDF round-trip/corrupt-metadata/Debug/DB scan tests; Telegram parser/getFile/download token-redaction/cap/path/group-id tests; OpenCode 10-file/order/rejection/redaction tests; extractor unit tests for success, control stripping, character/raw-output truncation, 100-page/no-marker vs 101-page/empty-101st-page marker once, page separation, timeout/kill+reap, temp cleanup, missing binary, empty/whitespace, nonzero exit, and fixed no-shell argv (`-l 101` probe); daemon loopback end-to-end tests for album grouping across polls and PDF fresh/stale/busy/queued paths, captions/fallback, PDF delimiter/no-files prompts, >10/unsupported/oversized/mismatched/download-failure/extraction-failure atomic refusals, album-with-PDF refusal, strangers/groups, duplicate update IDs, stale Send anyway/Discard/expiry/failure, busy Queue/Interrupt/queued dispatch/failure, prompt failure no-retry, form bypass, logs/DB no leaks, image/album regressions, and single-image regressions. Target-host live verification (2026-12-31, deployed main `4b5f4a1`/schema v9, Issue #33): real synthetic-caption JPEG photo through GhostLink bot with the OpenCode Go provider and durable outbox delivery, real permission Once flow, metadata-only SQLite (inbox metadata 1, pending/queued 0), 0 base64/data URLs in journal, and local TUI bridge images both directions (31 loopback tests); see the [image attachments live report](isolation/2026-12-31-image-attachments-live.md). On 2027-01-02 P0.1 deployed release `f5d64a4`/schema v9 and live-verified synthetic multi-image albums and single PDF documents: a two-image album was accepted as one ordered prompt and a 622-byte synthetic PDF yielded 47 extracted characters, both with final answers delivered through the durable outbox; `pdftotext` 26.12.0 was verified executable/working as `ghostlink` under service hardening; attachment metadata rows were 7 (`image:3`, `pdf:2`, `voice:2`), bad payload/base64/data-URL counts were `[0,0,0]`, journal payload scan found 0 leaks, and privileged/owner read-only health checks passed. No schema migration or hardening/permission-baseline changes occurred at P0.1; later on 2027-01-02 P1.7 deployed release `d1f1e43`/schema v10 with verified pre-v10 backup and schema v10/legacy attachment decode checks, attachment metadata rows 7 / base64-data-URL patterns 0, active runs 0, outbox pending/sending 0, no hardening/permission-baseline/model changes (see the [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md)). Issue #95 opt-in voice remains disabled by default and was not live-verified: the temporary probe failed, the owner postponed voice, and config was reverted to pre-media without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`); explicit opt-in and a separate live gate are required before enabling. See the [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md). Voice transcription itself follows **I14** below. |

| **I14** | **Voice transcription is explicit opt-in, bounded, and transient.** Voice messages are accepted only when `[voice] transcription_model` is explicitly configured as a validated plain `provider/model` reference (no variant, whitespace, control, path, URL, traversal, or backslash syntax); absent/empty disables voice and yields `Voice messages are not enabled.` with no download/catalog/transcription/prompt/run/retry. Before any download in fresh/confirmed/queued dispatch (and not before busy-session pending), GhostLink queries the location-scoped catalog `GET /api/model?location[directory]=<trusted project>&types=chat` with the URL-encoded exact trusted path and requires an exact enabled match for the configured provider/model with `type` `chat` or `transcription` and `capabilities.input` containing `audio`; missing, disabled, wrong-type, non-audio, or catalog-error states yield static `Voice transcription is not available right now.` with no download/transcription/prompt/run/retry. Voice bytes are downloaded only at dispatch with a validated relative path, disabled redirects, 30 s timeout, zero-byte rejection, hard 10 MiB streaming cap, and Ogg/Opus magic (`OggS` at start, `OpusHead` within the first 64 bytes); mismatches/oversized/download failures get static refusals with no transcription/prompt/run/retry. Transcription uses only the experimental `POST /api/experimental/generate/transcription` endpoint with body `{model:{providerID,id},audio:{data:<base64>,mime:"audio/ogg",name:"voice.ogg"}}`, locally validated model reference and Ogg/Opus bytes, 60 s timeout, single attempt, no retry; base64/audio exist only transiently in memory and the loopback request, and no request body is logged. Response `{data:{text,...}}` tolerates extra fields, trims text, and rejects empty/whitespace/>20,000-character/malformed results; the transcript is transient prompt text with no prompt `files`, never stored in SQLite (including `prompt_text`, pending, or queued rows), logs, or `Debug`, and never executes slash commands or forms even if it starts with `/`. Busy, stale, and queued paths store only safe voice metadata (no transcript) and transcribe once at dispatch; failures are static and never retried/replayed. No local STT/Whisper engine is added; production stays disabled until the owner configures an audio-capable model and live-verifies synthetic audio. | Config/CLI tests for absent/empty/valid/invalid model, unknown fields, safe summary, and side-effect-free `--check-config`; core `VoiceAttachment` metadata bounds/Ogg magic/Debug/album refusal tests; Telegram voice parser/mime/duration/size/combined-media/album/download-cap/redaction tests; store schema v9 v2 voice round-trip/duration/mixed/corrupt/Debug/DB scan tests; OpenCode `ModelInfo` type/audio parsing, location-scoped validation (missing/disabled/wrong-type/non-audio/error), transcription request shape, success trim/extra fields, empty/whitespace/overlong/malformed/HTTP/transport single-attempt/scrubbed errors/Debug redaction/local invalid-input rejection tests; daemon mock end-to-end tests for disabled fresh/stale/busy no backend, fresh success/no files/one prompt/transcript slash/form bypass, model missing/disabled/non-audio/catalog error, metadata/oversize/magic/download/transcription failures no run/retry, stale placeholder/metadata/TTL Send anyway/Discard/expiry/long document/failures, busy Queue/Interrupt/queued dispatch/failure no requeue/retry, prompt failure no retry, logs/DB no transcript/audio/base64/file_id/token leaks, and image/album/PDF regressions. Voice is not live-verified or enabled in production; under P0.1 (2027-01-02) the temporary probe failed (HTTP 404 then empty/transient timeout), the owner postponed voice, and config was reverted to pre-media without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`); explicit opt-in and a separate live gate are required before enabling. See the [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md). |
| **I15** | **Ingress rate limits are enforced after allowlist/private admission and before inbox/parse/backend/actions.** Per `(from_id, chat_id)` token buckets cover independent Message (default capacity 20, refill 30/min), Callback (12, 12/min), and Emergency (5, 5/min) streams with continuous per-second refill from per-minute rates. `/cancel` and `/stop` (including optional valid `@bot` suffix, no extra arguments) use the Emergency bucket; all other messages/media/commands (including `/mode` in both modes) use Message; callbacks use Callback. Album items reserve one Message token per `(chat_id, media_group_id)` on the first item; covered members consume no additional tokens even when the bucket is depleted, and a denied group is marked denied for a 15 s TTL so all remaining items are dropped without tokens or partial inbox rows. Checked after admission and duplicate `update_id` check; over-limit messages/album items/callbacks are acknowledged so offsets advance and produce no inbox row, parsing, backend call, pending-action consumption, queued change, or Telegram action. At most one static content-free best-effort warning per chat per 60 s window is sent for over-limit message/emergency drops (callback drops are silent); warning send failure is logged statically and never fails the poll loop. Bucket, album-reservation, and warning maps are bounded in memory (512 entries each) with idle GC/eviction and reset on restart; `[rate_limits]` is optional, `deny_unknown_fields`, fail-fast validated (enabled default true, capacities 1–1000, refills 1–10000/min), changed only by config file + service restart with no live reload, and `enabled=false` disables enforcement for rollback. Logs contain only static metrics/identifiers (rate-limited count, stream kind, warning flag, error kind), never message text, captions, command arguments, callback data, file IDs, or tokens; no SQLite schema change. | Config defaults/overrides/invalid/unknown/CLI tests asserting safe summaries and no raw values; rate-limit unit tests for burst/continuous refill/stream and key isolation/emergency classifier parity with parser/album one-token reservation/denied-group TTL and expiry/warning window/bounded maps with idle GC and eviction/disabled bypass/restart reset; poller mock tests for allowlist/private admission before limits, normal prompt pass, burst drops with no inbox/backend/actions, warning once per chat/60 s and best-effort send failure, callback spam with no answers or pending-action consumption, ten-item album one token, denied album with no partial inbox, duplicate update no token consumption, `/cancel` and `/stop@bot` working while Message is depleted, command parsing bypass on drops, disabled bypass, injected clock refill, and no content/base64/file ID/token leaks in logs or SQLite. |

Additional limits:

- Ingress rate limits (Issue #117, I15): applied after allowlist/private admission and duplicate
  `update_id` check and before inbox insertion, parsing, backend calls, or actions, using
  memory-only bounded token buckets per `(from_id, chat_id)` for Message, Callback, and Emergency;
  album reservations use one Message token per `(chat_id, media_group_id)`; at most one static
  content-free warning per chat per 60 s is sent for message/emergency drops; `/cancel`/`/stop`
  (optional `@bot`) use Emergency; over-limit updates are acknowledged/dropped with no partial
  state; config `[rate_limits]` is optional fail-fast default-enabled (20/30, 12/12, 5/5 per
  minute) with capacities 1–1000 and refills 1–10000/min, file+restart only, `enabled=false`
  rollback; maps are capped at 512 entries with GC/eviction and state resets on restart; no
  schema change. See architecture §5.15.
- Scoped Telegram command-menu lifecycle (Issue #119, ADR-0007 §6): startup and graceful shutdown
  use `setMyCommands`/`deleteMyCommands` scoped to `BotCommandScopeChat` for positive allowlisted
  owner private chats only (derived from `allowed_user_ids`; non-positive/duplicate/out-of-range
  IDs ignored), never a global menu and never for strangers/groups. Only validated implemented
  commands are advertised (`BotCommand` 1–32 lowercase ASCII letters/digits/underscore names and
  1–256 non-whitespace, non-control descriptions, at most 100 entries); command names/descriptions
  contain no secrets, paths, or user content. Sync and clear are sequential per owner chat under
  bounded total timeouts (5 s each, well below `TimeoutStopSec=20`) and are best-effort: failures,
  `false` results, and timeouts log static operation/error-kind/numeric HTTP status/count fields
  only—never chat IDs, tokens, command content/descriptions, or raw Telegram error descriptions—and
  never fail startup/`READY=1`, shutdown, `clean_shutdown=1`, or exit 0. Repeated clear is
  idempotent. A crash/SIGKILL/power loss can leave the scoped menu visible until the next daemon
  start or P1.7 fallback clear; normal startup/graceful stop never leaves non-working commands.
  No config, schema, unit, or model changes are involved.
- Pult/bridge modes and unconditional Telegram prompt marker (Issues #121/#136, ADR-0007
  §1–§2, ADR-0008): per-chat `pult`/`bridge` lives in existing schema v10 `chat_settings` (`pult`
  default for missing/new chats); `/mode` is strict core parsing handled in both modes on the
  Message rate-limit stream (never Emergency). Commands are parsed by the daemon in both modes
  and unknown/malformed slash input gets static replies, never a prompt; captions/attachments
  still never execute commands or forms. Bridge mode without a bound session returns a static
  `/resume`/`/new` instruction before media metadata/download/preparation, backend calls, session
  creation, runs, or queueing; stale input still confirms through the normal one-time TTL flow
  and yields the same instruction on Send anyway. Bridge mode with a bound session uses the
  existing daemon pipeline targeting the exact trusted bound session (no bridge-only shortcut or
  auto-create); pult auto-create behavior is unchanged. **Every Telegram-originated prompt that
  reaches OpenCode in either mode** carries the plain-text final line `└─ Отправлено из
  Telegram` appended exactly once transiently at prompt request build/dispatch (text,
  image/album caption or fallback, PDF extracted-text block, voice transcript, and
  queued/busy/stale-confirmed dispatch); it never enters SQLite inbox/`prompt_text`/pending/
  queued/outbox rows, logs, or `Debug` with content, and cannot trigger commands/actions. Final
  answers and notices use the same durable outbox/permission/form semantics in both modes.
  `/status` and `/help` show mode/trusted project/session/none and live shared mirror state
  (`Mirror: disabled` only when no session is bound, `Mirror: active` for a bound session in
  `pult` or `bridge`, or `Mirror: paused: session unavailable`), never paths. **No new security
  invariant is added: I1–I15 remain preserved**, and this step adds no schema, config, unit,
  model, host, alias, switch-marker, or cutover changes; the full-session mirror is the separate
  ADR-0008 bullet below.
- Full-session TUI/GUI↔Telegram mirror (Issues #123/#136, ADR-0007 §3, ADR-0008): only
  allowlisted positive private chats with a bound safe session are polled, in **both `pult` and
  `bridge` modes**, every `[bridge] mirror_poll_ms` (default 1000, valid 750–5000) with global
  `max_concurrent_mirrors` (default 4, valid 1–32) bounded tasks and error backoff 1/2/4/8/15 s
  capped at 15 s; unbound chats never mirror-poll, idle sessions continue mirroring, and shutdown
  cancels/joins bounded. Selection includes both `type=user` and `type=assistant` messages
  (newest-first pages sorted oldest→newest); idle/system/synthetic/skill/shell/compaction/switching
  messages are ignored. Existing schema v10 `bridge_cursors` (`last_message_id`/`last_created`)
  metadata stays unchanged (no schema migration, no new config field): fresh bootstrap stores the
  newest mirrorable user/assistant message without forwarding history, existing cursors resume,
  session changes reset/bootstrap, and the cursor advances only after delivery or permanent skip.
  User messages preserve existing text and inline JPEG/PNG/WebP image mirroring (≤4 valid images,
  ≤10 MiB decoded each, MIME+magic validation, base64 length bound, HTML escape/chunking ≤4000
  UTF-16, caption budget ≤1000, escaped italic signature
  `<i>└─ Отправлено с <instance_label>.OpenCode.TUI</i>` last-chunk only) and echo suppression via
  existing `telegram_origin_skip_reason` (`└─ Отправлено из Telegram`, legacy prefix/ID, daemon
  `msg_<32 lowercase hex>` prompt ID, own bot messages). Assistant messages mirror only completed
  visible text via `SessionMessage::assistant_text()` (text parts only; reasoning/tools/non-text
  ignored and no assistant images): if `finish` is absent (streaming/partial) the message is not
  mirrored and the cursor is not advanced past it; the polling cycle stops and retries so the
  finalized text is delivered once. If `finish` is present and text is empty/whitespace/tool-only,
  it is skipped with a static log reason and the cursor advances. Finalized non-empty assistant
  text is HTML-escaped/chunked ≤4000 UTF-16 with the distinct escaped italic signature
  `<i>└─ Ответ из <instance_label>.OpenCode.TUI</i>` appended only to the last chunk. Critical
  dedupe: each assistant message's origin is its nearest preceding user message in the ordered
  session sequence; if that user is Telegram-originated, the assistant is skipped with a static
  log reason and the cursor advances (all assistant entries after that Telegram user prompt are
  skipped until the next user prompt, so the durable outbox final answer is delivered once with
  no duplicate mirror or signature). TUI-originated assistant entries with a `finish` and
  non-empty visible text are mirrored once (including tool-call steps with visible text);
  empty/tool-only steps are skipped/advanced. Origin lookup uses bounded OpenCode
  `GET /api/session/{id}/message` pagination (`limit` ≤200, first page `order=asc|desc`, optional
  `type=user|assistant`, opaque `cursor`): at most 4 message pages and 4 older origin-lookup
  pages per chat polling cycle, never unbounded; cursor requests omit `order` (API rejects
  cursor combined with order) and keep the same optional `type` filter as the first page, and
  origin lookup follows the same unfiltered cursor chain as the first message page while
  retaining only `type=user` nodes; if origin truly cannot be determined after the
  bound (or no preceding user exists), the assistant is fail-safe skipped with a static log reason
  and cursor advanced rather than risking a duplicate Telegram answer, while transient lookup
  errors back off retaining the cursor. Availability/pause semantics are unchanged: exact trusted
  project `location.directory` comparison before sync; 404/deleted, archived, missing/mismatched
  location, or invalid session IDs pause that chat/session with `Mirror: paused: session
  unavailable` and one static content-free notice per pause event (no spam, no auto-switch);
  transient 5xx/network errors back off without pausing; resume only after an explicit successful
  `/resume`, `/new`, or `/mode` change; switching between pult and bridge with a bound session
  keeps mirroring active. Mirror delivery is direct best-effort and not the durable outbox
  (ambiguous sends/crash may duplicate at-least-once or lose a mirror message); no mirror
  text/caption/bytes/base64/signature/payload enters SQLite inbox/outbox/pending/queued rows,
  logs, or `Debug` (only cursor metadata is stored). Logs contain only static
  kinds/reasons/counts/safe IDs/error kinds/HTTP statuses, never content, captions, filenames,
  base64, paths, tokens/passwords, or the full signatures; `SessionMessage`/`SessionFile` `Debug`
  and `send_photo` errors redact text/content/data/names/captions/bytes/token; `[bridge]`
  fail-fast config errors never echo raw values. **I1–I15 remain preserved; no new invariant is
  added; no schema migration, config, unit, model, host, voice, or hardening changes.** The
  earlier P1.5/P1.7 pilot smoke was user-only/no-assistant historical evidence; Issue #136
  full-session mirror implementation is repository-side and host deployment is pending an owner
  local-admin window. P1.8 must include an expanded mirror security review.
- Session aliases and durable switch markers (Issue #125, ADR-0007 §7 / P1.6): chat-scoped aliases
  live in existing schema v10 `session_aliases` metadata (trusted project config key, validated
  safe session ID, alias matching `[a-z0-9][a-z0-9_-]{0,31}`, timestamps; no message content,
  paths, titles, or base64; no schema change). Core parsing is strict: `/alias <name>
  [session-id]` validates the alias and optional session ID, `/aliases` takes no args, `/unalias
  <name>` requires one valid alias, `/resume` continues accepting alias-shaped session-ID tokens;
  invalid/missing/extra/uppercase/leading-separator/malformed forms return static errors without
  echoing raw input and use the Message rate-limit stream (never Emergency). Alias save/resolve
  validates before touching the binding: safe session ID, OpenCode `get_session` success
  (404/error static), reject archived sessions, and exact `location.directory` equality with the
  current trusted project path (no canonicalization, no user paths); the stored `project_name` is
  the trusted config key. Validation failures, duplicate/collision/other-project conflicts, and
  store errors return static replies without saving, changing binding, echoing raw store
  errors/paths/titles, or emitting a marker; alias commands are allowed during an active run and
  never change the bound session. `/resume <alias|session-id>` resolves a current chat/project
  alias first, rejects static when the alias exists only in another project in this chat without
  trying it as a session ID, otherwise preserves every existing direct `/resume` check
  (active-run block, current project, 404/error, exact path, archived rejection, active_sessions,
  local active run); failures emit no marker. `/sessions` labels use `- <alias> (<short-id>) —
  <title>` (else full safe ID) scoped to chat/current project with sanitized titles and no paths;
  `/status`/`/help` show `Session: <alias> (<id>)` or existing `Session: <id>`/`none` alongside
  unchanged live mirror state. Switch markers are exact plain text `─── переключено на <project>
  / <label> ───` with trusted project key and label alias (chat/project scoped) else short first-8
  ASCII ID else `none`, enqueued exactly once through the durable outbox plain-text path with wake
  FIFO before the command reply on successful `/project` change, `/resume`, `/new`/automatic pult
  session creation, and actual explicit `/mode` change; same-mode `/mode`, already-selected/
  blocked/failed/no-op commands, and alias create/list/delete emit none. Markers never go to
  OpenCode/model or into prompts/captions/queued/pending/inbox; logs contain only static events
  and never marker text, project, alias, or session label; terminal outbox cleanup scrubs marker
  payload. No additional config, schema, unit, model, or voice changes; **I1–I15 preserved** (no
  new invariant); deployed on the target host in the 2027-01-02 P1.7 release (`d1f1e43`/schema
  v10) with the alias/marker pilot checks completed. See architecture §5.19.
- `callback_data` is limited to 64 bytes; it carries a short random key and action prefix, never a
  command or path.
- Native draft Stop is an interactive action: `stopped_message_generation` is not persisted in
  `inbox`, the interrupt is a single direct OpenCode request (no outbox retry or automatic
  retry), and the per-run claim/one-interrupt guarantee is in memory (reset on daemon restart);
  only the resulting terminal aborted notice and an interrupt-failure informational notice use
  the durable outbox.
- The "Always" option first shows the exact rule that will be saved.
- A command longer than one Telegram message is delivered as a file before any approval buttons;
  if the full content cannot be delivered, approval buttons are not shown and the request is denied.
- Permission actions are one-time, bound to `from.id`/chat, and expire by TTL with an automatic
  single `reject`; a reject clears sibling permission buttons in the session and stale inline
  keyboards are removed best-effort with `editMessageReplyMarkup`.
- Form actions are one-time, bound to `from.id`/chat/session/form, and expire by TTL; option
  callbacks carry only `fo:<key>:<index>` / `fc:<key>`, the key is one-time, and the option index is
  validated against the stored current field. Full form content is rendered as escaped HTML or
  sent as a document before any answer controls; delivery failure shows no controls and cancels
  fail-safe once. Free-text answers are accepted only from the owner-bound chat for the active form
  field that allows custom/empty-option input, option-only text receives a reminder instead of a
  prompt, and form title/fields/options/answers/free text are never logged, are redacted in
  `Debug`, and are cleared from SQLite on submit/cancel/expiry/settlement. Cancel, expiry,
  `form.replied`/`form.cancelled` events, and run finalization clear local form actions and stale
  keyboards; no form answer or cancellation is retried automatically after a failure.
- Trusted work context: project names come only from the `[projects]` config map; user-supplied
  filesystem paths are rejected before lookup (path-like/unknown `/project` arguments get a safe
  reply pointing to `/projects`), and only a trusted config directory is ever sent to OpenCode as
  `location.directory`. Selected project names are stored in `chat_state` (introduced in schema
  v6; schema v7 added the outbox, schema v8 added only the numeric `runtime_state` table,
  schema v9 adds only nullable `attachment_json` safe image metadata columns, and schema v10
  adds only metadata-only chat mode, alias, and cursor tables) and bounded;
  stale names no longer in config fall back to the sorted default and repair state. `/sessions`
  and `/resume` operate only on the current trusted project using exact configured path string
  comparison (no canonicalization); `/resume` refuses sessions with a missing or mismatched
  location, validates session IDs as safe path segments, blocks during active runs, refuses
  targets active in OpenCode or locally, and fails closed if active state cannot be verified. `/new`
  and `/project` are blocked during active runs; `/project` switching clears the session mapping
  without creating a session. Project names, paths, session titles, and raw command arguments are
  never logged; session titles are display-sanitized (control characters collapsed, truncated), and
  OpenCode list/get errors are sanitized and not echoed to logs.
- Open-confirmation reconciliation (Phase 4.3.1): on daemon startup and every SSE reconnect, the
  daemon reads OpenCode pending permissions/forms only for relevant sessions derived from
  already-stored active runs, unconsumed local permission actions, and active local forms.
  Session IDs are validated as safe path segments before `GET /api/session/{id}/permission` and
  `GET /api/session/{id}/form` paths are built (form IDs returned in lists must also be safe
  segments); the session set is deduplicated, sorted deterministically, and bounded to 64
  sessions per pass. Reads use existing loopback Basic auth, perform one attempt with no retries,
  tolerate unknown fields/optional form state, and return sanitized token-safe errors. If either
  read fails or is malformed, that session fails safe: existing local actions/forms/UI are kept
  untouched and nothing is invalidated, recreated, approved, rejected, answered, or cancelled
  from missing data; logs carry only session IDs, static error kinds, and HTTP status codes;
  other sessions still reconcile and existing local expiry/resume continues. Only when both reads
  succeed are local unconsumed permission actions absent from the server pending list consumed
  per key/session/kind and local active forms absent (or reporting a non-`pending` state)
  invalidated to cancelled, with expiry tasks aborted and stale keyboards removed best-effort and
  **no** `reply_permission`/`cancel_form` call. Server-pending entries unknown locally pass
  through the normal handler flow: active-run positive-private owner chat only, full escaped
  content or document before buttons/controls, one-time TTL actions/expiry, Always preview,
  reject sibling clearing, and fail-closed delivery deny/cancel. Reconciliation never
  auto-approves/answers a pending confirmation. Duplicate prevention keeps existing local
  progress/keyboards/actions intact; request IDs already seen locally (including consumed actions
  whose reply failed) are never re-shown or resubmitted automatically, and locally
  active/submitting/terminal forms with the same ID are never recreated or reset (`submitting`
  cleanup still runs without resubmission). No permission/form content, callback keys, tokens,
  or error payloads are logged; schema v9 adds only nullable attachment metadata columns and
  schema v10 adds only metadata-only chat mode, alias, and cursor tables.
- Model selection and status: `/models` and `/model <provider/model>` are scoped to the current
  trusted project directory (`GET /api/model?location[directory]=<trusted path>&types=chat`, encoded
  as a query pair; never server cwd or a user path). `/model` syntax is a bounded validated
  `provider/model` string (ASCII alphanumerics plus `.`, `_`, `-`, and for model IDs `/`, `:`, `@`;
  no whitespace, control characters, `..`, `//`, URL/query syntax, or backslashes); missing/extra/
  invalid arguments get static usage/invalid replies and raw arguments are never echoed. `/model`
  requires a current trusted project and stored session mapping, blocks while that session has an
  active run, fetches the session and refuses missing/mismatched `location.directory` values
  fail-closed, then accepts only an exact `providerID` + `modelID` match among enabled chat models
  from the current project catalog before a single `POST /api/session/{id}/model` with no automatic
  retry. Unknown, disabled, or other-project models are refused with a static `/models` hint and no
  POST. `/models` filters disabled entries (`enabled != false`), deduplicates/sorts by
  provider/model, refers only to safe bounded identifiers, display-sanitizes/truncates names,
  caps output at 30 lines with a count/hint, and marks the current model only if the session lookup
  matches the current trusted project. Model selection is stored in OpenCode session state, not
  SQLite (schema v7 added only the outbox, schema v8 added only numeric `runtime_state`,
  schema v9 adds only nullable attachment metadata columns, and schema v10 adds only metadata-only
  chat mode, alias, and cursor tables; no model fields), so no persistent model fields are
  written; `/status` reads the session model (with optional validated `#variant`) or reports
  `none`/`unavailable`.
  `ModelInfo` / `ModelRef` parse tolerantly but the client validates non-empty safe bounded IDs and
  scrubs project directories and model identifiers from API errors; credentials/base URL remain
  scrubbed as before. Model catalog contents, names, IDs, and status values are never logged and
  are displayed only to the allowlisted owner in Telegram control replies; logs carry chat
  identifiers, counts, and static statuses only. Model list/set calls perform one HTTP attempt with
  no automatic retry (no prompt replay or mid-run mutation).
- Streaming drafts: `sendMessageDraft` is used only in positive private chats for an active
  GhostLink run, with a distinct positive per-run `draft_id` (the positive run ID), and never for
  groups, inactive/other sessions, or unauthorized users. Drafts are ephemeral (private chats
  only, ~30 s) and never persisted in SQLite; previews are capped at 4096 UTF-16 code units with
  scalar-boundary truncation, throttled to at least one second, changed-only/coalesced, and never
  queued unboundedly. Tool progress is reduced to a short sanitized ASCII name/status line
  (`Tool: <name> — running/completed/failed`, generic fallback) with no raw JSON, arguments,
  commands, progress details, or error messages. Streaming text/tool payloads and previews are
  never logged; decoder/preview `Debug` output is redacted, malformed/unknown/other-session/
  duplicate/stale events are ignored at debug level without content, and draft send failures are
  non-fatal and logged with static error kind/code only. Pending drafts are aborted before final
  normal-message delivery, terminal notices, cancellation/interrupt, queued next runs, and stale
  drafts are dropped during reconciliation; stopped draft streams stay suppressed for that run ID,
  so late streaming events cannot respawn drafts after a stop or finalization. The final answer
  invariant is unchanged and still uses the normal `sendMessage`/document pipeline. The Telegram
  client validates positive private `chat_id`, positive `draft_id`, UTF-16 text length, strict
  `true` result, and single-attempt sanitized errors. Streaming drafts request `can_stop: true`
  and `keep_on_stop: true`; false flags are omitted from the JSON body.
- Native draft Stop (Phase 3.3): Telegram's `stopped_message_generation` update has **no
  `from.id`**, so authorization validates the numeric private `chat.id` against the allowlist and
  requires the chat type to be strictly private. Strangers, groups, supergroups, channels,
  missing/non-positive chat IDs, invalid chat kinds, and missing/non-positive `draft_id` values
  are rejected silently before any handler, state mutation, Telegram send, or backend call; the
  update is not written to `inbox`, and the polling offset advances after rejection. The adapter
  parses only `update_id`, numeric `chat.id`, chat type, numeric `draft_id` (admission requires
  it to be positive), and optional positive `message_thread_id`; it never stores or logs raw
  payloads/extra fields. An admitted
  stop can affect only an active run whose `id == draft_id` and whose `run.chat_id` equals the
  admitted `chat.id`; unknown, inactive, or wrong-chat draft IDs are ignored. A per-run atomic
  native-stop claim allows at most one OpenCode interrupt call per run; duplicate/replayed stops
  do nothing and no automatic retry occurs (including after interrupt failure). The interrupt is
  a direct interactive single attempt, never outboxed or retried; on success drafts are stopped
  and suppressed and queued prompts for the session are cleared (aligned with `/cancel`), with no
  immediate chat reply/callback answer and with the normal `RUN_ABORTED_NOTICE` delivered later
  through the outbox from the terminal interrupted event/reconciliation. On interrupt failure the
  handler keeps the run and queue unchanged, keeps drafts suppressed, logs only identifiers and
  static error kind/status, enqueues one static informational notice through the outbox, and
  ignores duplicate stops. Stop handling logs contain only run/session/chat/draft identifiers and
  static statuses/error kinds — never request/update payloads, prompts, tokens, or error
  descriptions. Schema stays v8; no persisted stop state is added.
- Stale-message confirmation (Phase 4.3a): admitted message updates are checked against the
  allowlist/private-chat admission first, then `message.date` is compared strictly against
  `timeouts.stale_message_secs` (`now - message_date > stale_message_secs`; equal threshold and
  future clock-skew timestamps are fresh). Stale messages with text are never parsed as commands,
  routed to forms, or handed to busy/prompt logic before confirmation: they create a durable
  `pending_actions` row of kind `stale_message` with a random 32-lowercase-hex key, original text
  stored locally in `prompt_text`, `from_id`/`chat_id` binding, and TTL
  `timeouts.confirmation_ttl_secs`. The direct HTML confirmation shows the full escaped original
  message; content over 3500 UTF-16 units is first sent as `stale-message-<short>.txt` and the
  buttons appear only after successful upload. Document upload failure creates no action, shows no
  buttons, and sends a fail-closed outbox notice; keyboard send failure consumes the action and
  notifies fail-closed; the inbox row is marked done so Telegram offset advances and the message is
  not redelivered. Callback data carries only `sa:<key>` (Send anyway) or `sd:<key>` (Discard),
  ≤64 bytes; the strict parser validates lowercase hex key length. Confirm/discard callbacks pass
  normal ingress admission plus atomic kind/from/chat/TTL one-time consumption
  (`take_pending_action_for_kind`); wrong user, wrong chat, group, malformed, wrong-prefix,
  expired, double-clicked, or replayed callbacks answer unavailable and never consume/execute
  another kind. Confirm removes the keyboard best-effort then dispatches the stored original text
  once through the normal fresh path (same strict command parser; plain text follows normal
  current-state prompt/busy/queue/free-text form logic; nothing is routed to a form or busy UI
  before confirmation). Prompt/OpenCode failures keep existing no-automatic-retry semantics. Discard
  consumes the action, removes the keyboard, and makes no backend/session/prompt change. Stale
  actions persist across restarts; expired actions are rejected lazily (never executed) and
  reconciled by atomically claiming `expires_at <= now` actions, clearing keyboards best-effort,
  and sending one expired notice; there is no background stale-expiry timer. Stale message text,
  stored prompt text, and callback keys are never logged; `Debug` redacts them. Stale messages
  without usable text receive the static only-text reply and create no action.
- Offline gap reporting (Phase 4.3a): schema v8 adds only `runtime_state(key, value, updated_at)`
  for small non-content numeric markers (schema v9 later adds only nullable attachment metadata
  columns, and schema v10 adds only metadata-only chat mode, alias, and cursor tables);
  `last_poll_at` (Unix seconds) is updated after every
  successful `getUpdates` poll (including empty/long-poll timeout responses) and never on a failed
  poll. Detection runs only after a successful poll (including the first poll after a restart);
  there is no separate startup report before success. First start (no stored value), gaps <=86,400
  seconds (strict > required), and future clock-skew timestamps never report; `last_poll_at` is
  never regressed by a backwards clock. When a gap is detected, one `OFFLINE_GAP_NOTICE` per
  allowlisted numeric user ID (used as a positive private chat ID; deduplicated, never groups or
  strangers) is enqueued through the durable outbox with per-incident dedupe key
  `offline-gap:<previous_poll_at>:<chat_id>` before advancing `last_poll_at`, so repeated polls,
  restarts, and a crash between enqueue and marker update do not duplicate the notice while a
  later separate gap incident reports again. The notice states only that GhostLink was offline
  for more than 24 hours and that Telegram may have dropped updates (no exact count, message
  content, or IDs). Poller logs contain only gap seconds and recipient/insertion counts, no user
  IDs or notice text; the outbox retains only its normal metadata/dedupe behavior. Stale updates
  that still arrive after a gap go through the stale confirmation flow above.
- Laptop/systemd lifecycle (Phase 4.4): `ghost-linkd` reads only `NOTIFY_SOCKET`,
  `WATCHDOG_USEC`, and `WATCHDOG_PID` for systemd integration (all optional; absent means no-op
  for local runs/tests). Notify datagrams are capped at 4 KiB and sent over `AF_UNIX` path or
  Linux abstract `@name` sockets; invalid values, send failures, and watchdog parse/mismatch
  conditions are logged once with static error kinds only, never raw socket values, payloads, or
  environment contents, and never fail the daemon or a run. Notifications do not authenticate or
  authorize anything: allowlist/private-chat admission, one-time TTL confirmations, permission
  checks, and no-prompt-replay semantics are unchanged; a watchdog timeout merely lets systemd
  restart the unit. `deploy/systemd/ghost-linkd.service` keeps its hardening directives
  (`NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=strict`,
  kernel/control-group protections, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`, empty
  capability sets, `StateDirectory` `0700`, `UMask=0077`, `LoadCredential=` lines) and uses
  `ProtectHome=read-only` (not `ProtectHome=true`): trusted project paths under `/home` need
  read-only traversal for startup config validation, while `/home` stays non-writable and OS
  permissions/ACLs still protect the owner home, SSH files, and non-trusted files (`ghostlink` has
  only `x` traversal on shared project parents/project directories, no read on contents). No bind
  mounts are used, and all other hardening lines remain intact. The unit adds `Type=notify`,
  `NotifyAccess=main`, `WatchdogSec=60`, `TimeoutStartSec=30`, `TimeoutStopSec=20` alongside
  existing `Restart=on-failure`/`RestartSec=5`; `opencode.service` stays `Type=simple` with
  `Restart=on-failure`, no `WatchdogSec` because OpenCode 2.7.0 does not send `sd_notify`, and
  `SuccessExitStatus=143` (Issue #80) so a requested stop (exit 143/SIGTERM) is clean
  (`inactive`/`Result=success`) instead of failed until `reset-failed`. The target host's
  installed `opencode.service` was updated and verified on 2026-12-31 (Issue #82; root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`): `systemd-analyze verify` passed,
  stop ended `inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`, start
  returned `active`/`Result=success` and remained `enabled`, unauthenticated `/api/info` returned
  HTTP 401, and all other lines/hardening were unchanged. SIGTERM/SIGINT
  cancels poll/event loops and background tasks, sends `STOPPING=1`, stops the outbox worker
  without discarding persisted pending rows, persists `runtime_state.clean_shutdown=1`, and exits
  successfully; SIGKILL/crash cannot set that marker. Startup after an unclean marker (`0`)
  enqueues one fixed content-free notice ("GhostLink restarted after an unexpected shutdown.
  Active runs and pending confirmations will be reconciled.") per allowlisted numeric ID as a
  positive private chat through the durable outbox with a per-incident dedupe key
  `crash-restart:<previous_started_at>:<chat_id>`; first start and clean restart stay silent.
  Markers are numeric `runtime_state` keys (`clean_shutdown`, `last_started_at`; schema v9 adds
  only nullable attachment metadata columns, and schema v10 adds only metadata-only chat mode,
  alias, and cursor tables) with no content, and logs carry only recipient/insertion counts and static statuses, never chat
  IDs or notice text. Startup marker updates happen only after fallible startup steps succeed and
  before `READY=1`; notice enqueue precedes marker updates so crash retries cannot duplicate the
  same incident. Sleep inhibition while any run is active is best-effort: a monitor spawns
  `systemd-inhibit --what=sleep --who=GhostLink --why=Active OpenCode run --mode=block cat` with
  piped stdin, `/dev/null` stdout/stderr, and a **cleared child environment containing only a
  minimal `PATH`** so daemon credentials/environment never leak to the child. Dropping stdin
  releases the logind lock; shutdown waits boundedly and kills/reaps a stuck child. Spawn
  failures, early child exits, or polkit denials are logged once with static error kind/exit
  status (no stderr/payload/secrets), never block runs or final delivery, and are retried only on
  the next idle→active transition. Polkit may deny inhibition under the hardened service user;
  this is documented as a best-effort feature to verify live, not a security boundary. The
  accepted policy is to keep this honest denial (`exit_code=Some(1)`, no sleep lock, runs
  unaffected, unit hardening unchanged) rather than add a broad polkit exception; any future
  narrow polkit exception would require security review and live verification.
- Incoming media attachments, albums, and voice (Issues #33/#93/#94/#95): only allowlisted
  private-chat messages are parsed for attachments; strangers and groups are rejected silently
  before any parsing/action/grouping/download/reply. The Telegram adapter accepts per item one
  `photo` (largest `PhotoSize` selected deterministically), one image `document` with MIME strictly
  `image/jpeg`, `image/png`, or `image/webp`, one non-album `application/pdf` document (exact
  trimmed/case-normalized MIME), or one non-album `voice` object (valid `file_id`, duration 1–300 s,
  optional `mime_type` absent or trimmed/case-insensitive `audio/ogg`, optional positive bounded
  `file_size`; no filename; any malformed/other MIME/combined media key/`audio`/voice in
  `media_group_id`/missing metadata becomes `MessageAttachment::Unsupported`). Optional caption becomes existing message
  text, optional positive bounded `file_size` (up to 1 GiB metadata; values over 10 MiB are
  retained only to refuse them without download), bounded printable ASCII `file_id` without
  whitespace, and optional filename sanitized to a safe basename and never used as a filesystem
  path. `media_group_id` is parsed only when 1–128 ASCII alphanumeric/`_`/`-` bytes and `message_id`
  only when positive; malformed group ids become `MessageAttachment::Unsupported` (atomic refusal).
  A PDF document or voice message carrying a valid `media_group_id` is also `Unsupported` so the
  album is refused atomically without download; albums remain image-only. Non-image/non-PDF
  documents, stickers, video, `audio` music files, animations, other media, combined media keys,
  and malformed/missing item metadata become `MessageAttachment::Unsupported`; an album containing any unsupported item is refused
  atomically, and oversized metadata or reported sizes over `MAX_IMAGE_ATTACHMENT_BYTES` (10 MiB),
  `MAX_PDF_ATTACHMENT_BYTES` (10 MiB), `MAX_VOICE_ATTACHMENT_BYTES` (10 MiB), or `MAX_ALBUM_BYTES`
  (30 MiB total) get static refusals without calling `getFile`. Albums are bounded to `MAX_ALBUM_IMAGES = 10` items; any caption-less
  album uses `Please analyze the attached images.` and albums with >10 items are refused
  atomically. Media messages bypass form free-text routing and are prompts; slash captions never
  execute commands (`command_parse` returns plain text for any attachment). Fresh media check
  existing-session busy state first; stop-and-confirm (`stale_message`), busy Queue/Interrupt
  pending actions, and queued prompts preserve only safe metadata lists plus caption and download
  only at dispatch. At dispatch `getFile` and the Bot API file endpoint
  (`<base>/file/bot<token>/<relative path>`) are used with validated relative `file_path` (bounded,
  no leading slash/`..`/control/whitespace/backslash/other bytes, segments URL-encoded), disabled
  redirects, 30 s timeouts, per-image/PDF 10 MiB and total album 30 MiB decoded streaming caps, and
  zero-byte rejection; token and `file_id` are scrubbed from errors and never appear in
  `Debug`/logs. Downloads are atomic per media request: all items are validated before one
  transient OpenCode call; any failure produces a static refusal with no OpenCode call/run and no
  retry. Downloaded bytes must be non-empty, at most 10 MiB per image/PDF/voice / 30 MiB total
  for an album, and match magic `FF D8 FF` (JPEG), PNG signature, `RIFF....WEBP`, the exact
  `%PDF-` prefix, or `OggS` plus `OpusHead` within the first 64 bytes equal to the declared
  MIME/kind; unknown or mismatched bytes are refused. Validated image
  bytes are sent only as a transient `POST /api/session/{id}/prompt` `files` array: single images
  keep `name: image.<ext>`; albums use ordered `name: image-1.<ext>`, `image-2.<ext>`, ... up to
  `MAX_PROMPT_FILES = 10` (same delivery/resume semantics); the OpenCode adapter revalidates
  count/MIME/base64/magic/per-file size/safe names before network, omits `files` when empty,
  scrubs prompt text/files/names from API errors, and redacts `Debug`. PDF documents and voice
  audio are never sent as prompt `files`; validated PDF bytes are written to a unique
  service-private temporary file
  (mode `0600` in the environment temp dir) and extracted by fixed binary `pdftotext` with fixed
  argv `-q -enc UTF-8 -f 1 -l 101 <temp_path> -` (bounded probe for the first 100 pages plus one
  extra), no shell, cleared environment plus minimal `PATH=/usr/bin:/bin`, null stdin/stderr,
  10 s timeout with kill+reap, 1 MiB raw stdout cap, and temp-file guard deletion on every
  success/error/timeout/drop path. Raw stdout is split on poppler form-feed page separators
  (`\x0c`, one per page including the last), the single trailing empty segment after the final
  separator is discarded, more than 100 pages (including an empty 101st page) marks truncation,
  only the first 100 pages are kept/joined, and page text is decoded lossily, stripped of
  NUL/control characters except newline/tab, trimmed, and bounded to 100,000 Unicode scalar
  values on UTF-8 boundaries with a fixed truncation marker appended once when a page/character/
  output limit is reached; empty/whitespace output, non-zero exit, timeout, encrypted/
  unreadable/corrupt input, I/O errors, and missing `pdftotext` produce a typed extraction failure
  and static refusal with no OpenCode call/run or retry. PDF prompt text is the caption or static
  fallback `Please analyze the attached PDF document.` followed by fixed delimiters
  (`----- BEGIN EXTRACTED PDF TEXT -----` / `----- END EXTRACTED PDF TEXT -----`) around the
  bounded transient text; no `files` entry is sent. Prompt/validation/OpenCode failures report
  static safe replies/notices, mark runs failed cleanly where a run was created, release in-flight
  state, and never retry or replay automatically. Validated voice messages are transcribed once
  with the experimental endpoint under **I14** only after explicit opt-in and catalog validation;
  the trimmed transcript (≤20,000 chars) is transient prompt text with no `files`, never persisted
  in SQLite/logs/`Debug`, and never executes commands/forms; static refusals cover disabled,
  unavailable/non-audio models, download/magic/oversize, transcription, and prompt failures with no
  retry. The attachment metadata persistence model introduced in schema **v9** remains compatible
  in repository schema **v10** (the attachment columns themselves needed no migration): Issue #33
  added nullable `attachment_json` TEXT columns on `inbox`, `pending_actions`, and `queued_prompts`
  via stepwise v8→v9 migration preserving all rows, and schema v10 (Issue #109) adds only
  metadata-only `chat_settings`, `session_aliases`, and `bridge_cursors` tables with the verified
  pre-v10 backup and migration checks described below; Issues #93/#94/#95 write a backward-compatible v2 JSON list
  `{"version":2,"attachments":[{"kind":"image"|"pdf"|"voice","file_id":...,"mime":...,
  "file_size":...,"file_name":...,"duration_secs":...}]}` (voice has no filename and requires
  bounded `duration_secs`) and decode legacy v9 single-image objects as one-item lists. Serialized
  metadata contains only safe fields (never bytes, base64, data URLs, extracted text, transcripts,
  or extra caption copies beyond existing text/`prompt_text` fields), is validated on read
  (corrupt/invalid/unknown kind/MIME/overlong/over-count/out-of-bounds/mixed-PDF-or-voice metadata,
  duration on image/PDF, missing/invalid voice duration, or embedded base64/data-URL markers fail as
  `InvalidData` without echoing content), and is redacted by `Debug`. Logs contain only chat/run/session IDs, static kinds/statuses, MIME,
  byte counts, character counts, truncation flags, and counts — never `file_id`, filename, caption,
  extracted text, transcript, audio bytes, base64, token, request URL, or error descriptions. Media messages are prompts
  and are not routed to free-text form answers. The extractor is injectable in tests so CI does not
  require `poppler-utils`; deployment must verify `pdftotext -v` is installed and executable under
  service hardening (no automatic install; missing binary yields the static refusal).
  Deployed and live-verified on the target host on 2026-12-31 (Issue #33): real synthetic-caption
  JPEG photo downloaded/validated and accepted by OpenCode through the durable outbox, real
  permission Once flow, no base64/data URLs in journal, metadata-only SQLite, and local TUI bridge
  images both directions (31 loopback tests). On 2027-01-02 P0.1 deployed release `f5d64a4`/schema
  v9 and live-verified synthetic multi-image albums and single PDF documents (two-image album;
  622-byte PDF with 47 extracted characters), both delivered through the durable outbox, with
  `pdftotext` 26.12.0 verified executable/working as `ghostlink` under service hardening.
  Attachment metadata rows were 7 (`image:3`, `pdf:2`, `voice:2`), bad payload/base64/data-URL
  counts were `[0,0,0]`, journal payload scan found 0 leaks, and read-only health checks passed; no
  schema migration or hardening/permission-baseline changes occurred; later on 2027-01-02 P1.7
  deployed release `d1f1e43`/schema v10 with verified pre-v10 backup and schema v10/media metadata
  checks, no hardening/permission-baseline/model changes. Issue #95 opt-in voice
  remains disabled by default and was not live-verified: the temporary probe failed, the owner
  postponed voice, and config was reverted to pre-media without `[voice]` (`640 root:ghostlink`,
  `voice_enabled=false`); explicit opt-in and a separate live gate are required before enabling.
  See the [image attachments live report](isolation/2026-12-31-image-attachments-live.md) and the
  [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).
- Durable Telegram outbox (schema v7): only informational replies/notices and final agent
  answers are persisted in `outbox`; action-bearing busy/permission/form keyboards and documents,
  `editMessageReplyMarkup` cleanup, and backend actions stay synchronous/direct with no automatic
  retry, while callback-query answers and streaming drafts are ephemeral and never written to
  SQLite. Strict global FIFO by row ID and a single worker preserve ordering and prevent concurrent
  sends; startup recovery returns interrupted `sending` rows to `pending` due immediately. Telegram
  `parameters.retry_after` is parsed only for HTTP/error code 429, accepting positive JSON
  integers clamped to 86,400 seconds; missing, malformed, zero, negative, fractional, or non-integer
  values yield `None` and fall back to bounded exponential backoff+jitter (base 1 s, cap 5 min,
  retries continue across >=10-minute outages). HTTP 429 never retries earlier than `retry_after`;
  transport drops/timeouts and 5xx retry; non-retryable 4xx mark the row failed with static error
  metadata. HTML 400 parse/entity/tag rejection falls back to plain text for that and remaining
  chunks; permanent final-answer document rejection atomically supersedes it with chunked fallback
  rows; final-answer rows use deterministic `final:<run_id>:...` dedupe keys so reconciliation does
  not duplicate queued answers, and a run becomes `Done` only after all final-answer rows are
  accepted. Permanent final-answer failure marks the run `Failed`, enqueues one terminal notice,
  and never replays the prompt. Outbox payloads/fallbacks/captions/filenames exist at rest only
  while pending/sending; terminal `done`/`failed`/`superseded` transitions clear them (with
  `PRAGMA secure_delete=ON`), retaining only minimal metadata/dedupe keys. Outbox `Debug` output
  redacts payloads, fallbacks, filenames, and captions; logs carry IDs, kinds, statuses, attempts,
  numeric API codes, and static error kinds only—never message/document content, token values, or
  Telegram error descriptions. A `sendMessage` timeout or crash after Telegram accepted a send but
  before local `done` may duplicate an informational message on retry; actions/approvals are never
  outboxed or duplicated.

### Schema v10 storage and migration safety (Issue #109; deployed on host in P1.7 on 2027-01-02)

- Schema v10 adds only three metadata-only tables: `chat_settings` (chat ID, validated
  `pult`/`bridge` mode defaulting to `pult`, timestamp), `session_aliases` (chat ID, trusted
  project config key, validated session ID, validated lowercase alias, timestamp, with per-chat
  uniqueness for alias and session), and `bridge_cursors` (chat ID + session ID composite key,
  optional bounded non-whitespace message ID, optional non-negative `last_created` timestamp, and
  `updated_at`). They never store message content, prompt text, file bytes, base64, data URLs,
  extracted text, transcripts, filesystem paths, or credentials. Store APIs validate all inputs,
  reject invalid/corrupt values with static errors (no echoed content), enforce alias collision
  and cross-project isolation, and isolate cursors per chat and session; `Debug` output contains
  only safe metadata.
- For file-backed databases older than schema v10, migration requires a verified pre-migration
  backup at `<db_path>.pre-v10.bak` (service-private mode `0600`). If absent, a consistent copy is
  created with SQLite's backup API and verified before migration; if present, it is opened
  read-only and must confirm the source schema version (9 for the v9→v10 path), `quick_check`,
  `integrity_check`, and table row counts matching the live pre-migration database. A corrupt,
  wrong-schema, or mismatched backup blocks migration and leaves the live database untouched at
  schema 9; an existing invalid backup is never overwritten or deleted.
- The migration and schema version bump run in one transaction. Before commit the store checks
  `PRAGMA quick_check`, `PRAGMA integrity_check`, preserved row counts for all existing tables,
  and decodes every existing `attachment_json` value across `inbox`, `pending_actions`, and
  `queued_prompts` (v2 lists and legacy v9 single-image objects) using the existing strict
  metadata decoder without echoing content. Any failure rolls back, leaving the live database at
  schema 9 with the verified backup available for restore. Fresh databases create schema 10
  directly without a backup; already-v10 databases reopen idempotently and ignore backup files.
  In-memory test stores skip only the file backup because no persistent file exists.
- `scripts/health-check.py` defaults to expected schema 10 and verifies the three v10 tables when
  expected schema is at least 10; `--expected-schema 9` remains supported for rollback/transition
  and skips the v10-table requirement. Rollback requires stopping the daemon, restoring the
  verified pre-v10 backup with service owner/`0600` permissions, verifying schema 9 and integrity,
  and checking with `--expected-schema 9`; data written after the backup is lost. Store/health
  errors and logs never include attachment content, prompts, paths, secrets, or raw SQLite error
  payloads. No host deployment or config/unit change is part of this schema step; ingress rate
  limits are implemented separately in Issue #117 under I15 (architecture §5.15), daemon `/mode`/
  bridge inbound routing in Issue #121 (architecture §5.17), full-session reverse mirror in
  Issues #123/#136 (architecture §5.18, ADR-0008), and session aliases/switch markers in
  Issue #125/P1.6 (architecture §5.19), all without schema changes.

## 5. Threat scenarios and controls

| Threat | Primary controls | Residual risk / notes |
| --- | --- | --- |
| A stranger finds the bot and sends `/start` or a prompt | I1, I2; silence and a content-free log entry | Telegram username discovery is out of scope; the bot must not advertise itself in groups. |
| Forged, replayed, or double-clicked callback | I7; validate `from.id`; random key; single-use row update; TTL; kind check; keyboard removal after use | Inline keyboards are removed best-effort; if removal fails, TTL and the one-time row still reject reuse. |
| Malicious `/project` or `/resume` argument (path traversal, arbitrary session ID, other project's session) | Ingress allowlist/private admission; strict core argument parsing rejects path-like values; config-key-only project lookup; safe session-ID segment validation; fetched session location must exactly match current trusted project path; active-run/active-target blocks; safe replies never echo raw paths | A compromised owner account can select any trusted configured project or resume any idle session in it, which is within owner authority; unknown/other-project sessions are refused. |
| Malicious `/model` argument, disabled/unknown model, or cross-project session/model manipulation | Ingress allowlist/private admission; strict bounded `provider/model` validation; catalog query scoped to exact trusted project `location[directory]`; require current session mapping with exact trusted location; require exact enabled catalog match; active-run block; single no-retry POST; errors scrub paths and model values; static replies never echo raw arguments | A compromised owner account can choose any enabled model in the trusted project, which is within owner authority; models outside the current project's enabled catalog or sessions in other locations are refused. OpenCode remains the source of truth for session model state. |
| Forged or replayed form callback, or plain text injected during a form | Ingress allowlist/private-chat admission; one-time TTL `form_choice` action bound to from/chat/session/form; option index validated against stored options; free text routed only to the owner-bound active field that allows it; option-only text becomes a reminder | Stale keyboards may remain visible if `editMessageReplyMarkup` fails, but consumed/expired actions reject reuse; form content/answers stay in SQLite only for the bounded TTL and are never logged. |
| Owner's Telegram account is taken over | Telegram cloud password (2FA), `deny` rules for destructive commands, full-command confirmation, short TTL | Account compromise is treated as owner compromise within approved limits. |
| Prompt injection from repository or web page | OS isolation (I3); OpenCode `ask`/`deny` rules (I4); explicit Telegram confirmation; rollback via worktree/snapshot | The user may still approve a malicious command after reading it; presentation must be clear and complete. |
| Agent tries to read bot token, `~/.ssh`, or other projects | Separate OS users, file modes, ACLs or container mounts, sanitized environment, `external_directory` deny, `*.env`/`*.env.*` read deny, `git push` deny | Requires `isolation-check` on the real host; container/host misconfiguration can break the boundary. |
| Agent uses Code Mode or `opencode_api` to call the OpenCode server or widen its own access | `opencode_api` deny, `execute` deny gate, curated `opencode://` allowlist (no permission-reply or session-permission mutations), OS isolation | If the operator enables `opencode_api`, curated routes (including form replies and session prompts) remain reachable; no permission self-approval was observed. |
| Secret committed to Git or pasted into an issue/PR | `.gitignore`, pre-commit hook, gitleaks CI, GitHub secret scanning and push protection; private reporting | If a secret was ever pushed, treat it as compromised and rotate it. |
| Secret appears in logs or outbound messages | I10, I11; structured logging allowlist; redaction; review of error paths; streaming drafts are ephemeral, private-chat/active-run only, capped, and never log assistant text/tool payloads; outbox worker logs only IDs/kinds/statuses/numeric API codes/static error kinds, redacts `Debug`, and scrubs terminal payloads | Debug modes must be opt-in and still redact tokens; pending outbox content remains in the 0600 SQLite file only until terminal delivery/failure. |
| Malformed or foreign streaming event leaks content or targets another chat | Active-run session lookup plus positive private chat ID; tolerant decoders with redacted `Debug`; strict tool-name allowlist and short status-only line; malformed/unknown/other-session/duplicate events ignored without content logs; stopped runs suppress new drafts; draft send failures non-fatal; final answer remains normal message | A compromised local OpenCode process can emit events for its own active sessions within the existing trust boundary. |
| Forged, replayed, or double native draft Stop (`stopped_message_generation` has no `from.id`), or stop interrupt failure | Require strictly private chat type and allowlisted numeric `chat.id`; reject missing/invalid chat or draft silently before any action; parse only identifiers/chat kind with no raw payload/log; `draft_id` (run ID) must match an active run with `run.chat_id == chat.id`; atomic per-run native-stop claim allows one direct interrupt call, no automatic retry; success stops/suppresses drafts and clears queue, failure leaves run/queue unchanged, logs static fields only, and enqueues one informational outbox notice; duplicate/replay is a no-op | A stop racing with normal completion may still deliver the final answer; a process crash after interrupt before offset acknowledgement can cause a redelivered stop to interrupt again after restart because the claim is in memory only; an already in-flight draft request may reach Telegram once at stop; informational failure notice may be delayed/retried via the outbox. |
| Missed volatile permission/form events, stale Telegram confirmation keyboards, or malformed confirmation list responses after restart/reconnect | Session-scoped single-attempt reads for validated safe session IDs only; fail-safe per session on any error/malformed response (keep local state, static logs, no auto decision); server-pending entries re-enter the normal owner/private/active-run full-content/document-before-buttons TTL flow; stale local actions/forms absent server-side are invalidated locally without backend decision/cancel; seen/consumed/terminal entries are never re-shown or resubmitted; bounded 64-session pass; no content/keys/tokens logged | A confirmation whose reply failed earlier may remain pending in OpenCode until the run ends/interrupts/expires; fail-safe keeps stale local UI until a later successful reconciliation or TTL expiry; recovered permission UI has no event `location.directory` line because the session list endpoint does not carry it; reconciliation runs on startup/reconnect, not as a continuous poller. |
| Duplicate Telegram update or redelivery | I9; unique `update_id`; inbox status transitions; duplicate check before rate-limit token consumption | Telegram may redeliver on slow acknowledgement; duplicates are ignored without consuming rate-limit tokens, while I15-dropped updates advance the offset without inbox rows. |
| Crash or timeout while sending a prompt | I6; persist `dispatching`; reconcile with OpenCode; ask user | Reconciliation cannot always prove the prompt was not accepted; asking is the safe default. |
| Stale update replayed or clicked after a long offline gap | I12 plus I7-style controls: strict `message.date` threshold before parsing/routing; full escaped content or document before buttons; one-time TTL `stale_message` action bound to from/chat/kind; `sa:`/`sd:` parser ≤64 bytes; confirm consumes before one-time fresh dispatch; discard has no backend effect; expired callbacks never execute; failures fail closed and notices are content-free | Stale keyboards may remain visible until clicked or reconcile if `editMessageReplyMarkup` fails, but consumed/expired actions still reject reuse; narrow crash windows around action creation/keyboard send or consume/dispatch are one-time safe and never duplicate execution. |
| Malicious, oversized, malformed, or type-confused image/PDF attachment or album item from the owner (or stranger/group sending media) | I1/I2 admission before parsing/download; per-item validated metadata, bounded `media_group_id`, album collection limits 1–10 items / 30 MiB total with 750 ms idle / 3 s max wait and inbox-before-ack for I15-admitted items (I15-dropped items acknowledged without inbox rows)/no-replay; atomic refusal of unsupported/non-image/malformed items, PDF-in-album, or over-limit albums; no `getFile`/download before admission or dispatch; validated relative paths, disabled redirects, 30 s timeout, hard 10 MiB per-item/PDF and 30 MiB total streaming caps, zero-byte rejection, magic/MIME/`%PDF-` match; no raw PDF/image pass-through as files; local PDF extraction only via fixed `pdftotext` argv/no shell/cleared env/10 s timeout with kill+reap, private `0600` temp file removed on every path, 1 MiB stdout cap, 100,000-char UTF-8 cap + marker, control stripping, static refusals on errors/empty output/missing binary; transient image data URL or delimiter-wrapped extracted text only to loopback OpenCode; schema v9 metadata-only v2 list persistence with legacy decode and redacted `Debug`; static logs; captions bypass commands/forms; failures never auto-retry | Telegram still sees the bot's static refusal reply for admitted owner media; a compromised owner account can send arbitrary bytes within the per-item/total limits, which are treated as untrusted model input (OS/permission boundaries unchanged); metadata (`file_id`, sanitized filename) persists for pending/queued/historical actions and inbox rows even though bytes/extracted text do not; PDF support requires `poppler-utils` verified under service hardening, otherwise PDF messages receive the static refusal. |
| Malicious, oversized, malformed, or type-confused voice message, experimental transcription endpoint misuse, or transcript leakage | I14 plus I1/I2 admission before parsing/download; strict `[voice] transcription_model` opt-in (disabled by default, no variant/whitespace/path/URL syntax); location-scoped catalog validation for exact enabled chat/transcription model with audio input; no `getFile`/download/catalog before dispatch; validated relative path, disabled redirects, 30 s timeout, zero-byte rejection, 10 MiB streaming cap, `OggS`+`OpusHead` magic within first 64 bytes; single-attempt 60 s experimental transcription request with locally validated model/audio, transient base64, no request-body logs, scrubbed API/transport errors (model/base64/data URI/filename/password/URL); trimmed non-empty ≤20,000-char response or static refusal; transcript only transient prompt text (no prompt files, never SQLite/logs/`Debug`, never commands/forms); no local STT; failures static/no retry | A compromised owner account can submit arbitrary voice bytes within 10 MiB / 1–300 s limits and opt in to an explicitly configured model, which is within owner authority; the experimental OpenCode endpoint may change or fail, leaving a static refusal with no prompt/run; production voice stays disabled until owner configuration and live synthetic verification; `file_id` and duration metadata persist in schema v9 `attachment_json` but audio/transcript/base64 never do. |
| Accidental flood, tight loop from the owner account, or rapid duplicate/callback/media spam | I15 plus I1/I2 admission first; duplicate `update_id` check before tokens; bounded per-chat Message/Callback/Emergency token buckets with continuous refill; album group single-token reservation/denied TTL; over-limit updates acknowledged and dropped before inbox/parse/backend/actions; one static content-free warning per chat/60 s best-effort; silent callback drops; bounded maps/GC; static logs | An allowlisted owner account can still send up to configured capacity immediately and emergency `/cancel`/`/stop` remains available via its independent bucket; tuning requires local config file + restart; over-limit updates are intentionally dropped (at most one warning) and are never persisted or replayed. |
| Laptop sleeps for hours and wakes | I12; check `message.date`; durable `runtime_state.last_poll_at`; report gaps over 24 hours once through the outbox to allowlisted private chats; reconcile active runs; best-effort `systemd-inhibit` sleep lock during active runs | Telegram retention may drop older updates; the gap is reported without claiming an exact count; stale messages that still arrive require confirmation. First successful poll after reconnect reports; failed polls do not update contact. Polkit may deny sleep inhibition under the hardened service (accepted honest-denial policy: no sleep lock, logged sanitized, never blocks runs, hardening unchanged). |
| Forged/invalid systemd notify environment, watchdog timeout, or notification failure | Optional env vars parsed strictly (`NOTIFY_SOCKET` path/abstract, positive decimal `WATCHDOG_USEC`, matching `WATCHDOG_PID`); 4 KiB message cap; static one-time sanitized warnings; no raw values/payloads logged; notify failures never fail daemon/runs; watchdog only triggers systemd restart, never bypasses ingress/authorization/confirmation checks; unit hardening preserved | A local process able to write the unit's notify socket already controls the service boundary; watchdog/SIGTERM cause restart or shutdown and startup reconciliation re-establishes truth from SQLite/OpenCode without replaying prompts. |
| Sleep-inhibitor child leaks environment, hangs, or is denied by polkit | Child spawned with cleared environment and minimal `PATH`, piped stdin, `/dev/null` stdout/stderr; monitor is best-effort; failures/early exits logged once with static kind/exit status; bounded release grace, kill+reap on shutdown/drop; no run/final-delivery dependency; accepted honest-denial policy (no broad polkit exception; future narrow change needs security review/live verification) | Without polkit permission or `systemd-inhibit`, no sleep lock is held; laptop sleep is still handled by reconnect/reconciliation, stale confirmation, and >24h gap reporting. |
| Unclean crash/restart marker spoofing or duplicate crash notices | Markers are numeric `runtime_state` values (`clean_shutdown`, `last_started_at`) in service-only SQLite; crash notice uses fixed content-free text, allowlisted positive private chats only, outbox dedupe key per previous start + chat; logs carry counts/static statuses only; first start/clean stop silent | A crash after startup marker update but before `READY=1` can produce one notice; repeated crashes of distinct starts notify per incident; ambiguous informational outbox sends may duplicate after timeout as documented for all notices. |
| Telegram outage or rate limiting | Durable outbox with `retry_after`, bounded backoff/jitter, startup recovery, deterministic final-answer dedupe; action-bearing UI remains direct/fail-closed and never retried; final answers finalized only after delivery | Informational responses may be delayed or duplicated after an ambiguous timeout/crash; never lose or duplicate an approval decision/action. |
| Stale/non-working Telegram command menu, scoped menu API failure, or slow shutdown cleanup | Scoped `setMyCommands`/`deleteMyCommands` only for positive allowlisted owner private chats; only validated implemented commands (no secrets/paths/user content); bounded 5 s total per sync/clear; failure/timeout static logs only (operation/count/error kind/numeric status, no chat IDs/tokens/descriptions) and never fails startup/READY/shutdown/clean marker/exit 0; idempotent clear; crash edge documented | A crash/SIGKILL can leave the scoped menu visible until the next daemon start or P1.7 fallback clear; Telegram may reject a menu call temporarily, in which case startup/stop continues and the menu refreshes on the next start/change event. |
| Bridge mode used without a bound session, stale bridge input confirmed after mode switch, missing Telegram-origin marker in pult/bridge, or prompt marker/command injection | Per-chat mode defaults to `pult` (missing rows/new chats); `/mode` strict parsing/static replies and allowed in both modes; bridge without bound session returns static `/resume`/`/new` guidance before metadata/download/backend/session/run/queue; stale messages still confirm through one-time TTL actions and post-confirm no-session check returns static guidance; bound bridge input uses the existing pipeline targeting the exact trusted session with no auto-create while pult keeps auto-create; every Telegram-originated prompt in both modes carries the fixed plain-text final line `└─ Отправлено из Telegram` appended exactly once transiently at dispatch (text/image/album/PDF/voice/queued-stale dispatch), never persisted in SQLite inbox/`prompt_text`/pending/queued/outbox rows or logged with content, never parsed as a command or form answer; commands/captions remain daemon-only; outbox/permissions/forms/queue semantics identical in both modes; live mirror state is disabled only when unbound and active for any bound session or paused: session unavailable from shared worker state | A compromised owner account can switch to bridge or bind any trusted session, which is within owner authority; aliases/switch markers were implemented under P1.6/Issue #125 and the P1.7 host cutover/fallback safeguards were executed on 2027-01-02 (release `d1f1e43`/schema v10; see the [P1.7 host cutover/reboot report](isolation/2027-01-02-p17-cutover-reboot.md)); Issue #136 full-session mirror + unconditional marker implementation is repository-side with host deploy pending owner local-admin window; P1.8 security gate remains pending and must include the expanded mirror review; marker text can appear in model context by design and is not a command/action. |
| Malicious, duplicate, cross-project, or stale session alias use, or switch marker leakage into model prompts/logs/SQLite content | ADR-0007 §7 / Issue #125: aliases are chat-scoped metadata in existing schema v10 `session_aliases` (no schema change); strict parser regex `[a-z0-9][a-z0-9_-]{0,31}` (1–32 ASCII bytes) plus strict `/aliases` no-args and `/unalias` one-valid-alias rules, static `CommandError` replies never echoing raw input, and all alias commands on the Message rate-limit stream (never Emergency). Alias save/resolve validates before store access: safe session ID, OpenCode `get_session` success (404/error static), non-archived session, and exact `location.directory` equality with the current trusted project configured path (no canonicalization, trusted project key stored—never a path); validation failures, collisions, duplicates, cross-project moves, and store errors are static, save nothing, and never change binding; alias commands allowed during an active run but emit no marker. `/resume <alias\|session-id>` resolves aliases first in current chat/project; an alias found only in another project in this chat is rejected static without trying it as a session ID, while no alias anywhere preserves existing direct-ID checks (active bound run, trusted project, 404/error, exact location, archived rejection, backend active_sessions, local active run); failures emit no marker. Replies/labels contain only safe alias, trusted project key, bounded short ID (first 8 ASCII chars), or `none`—never paths/titles/content/full IDs in alias listings. Switch markers are exact static plain text `─── переключено на <project> / <label> ───` enqueued only through durable outbox `NewOutboxMessage::text` notifications (wake/retry/FIFO/terminal scrub) exactly once before the reply on successful `/project` change, `/resume`, `/new`/automatic pult session creation, and actual `/mode` change; no marker on failures/blocked/no-ops/same-mode/alias CRUD. Markers are never sent to OpenCode/model and never enter prompts, captions, queued prompts, pending actions/forms, or inbox; logs are static only and never contain marker text, project name, alias, or session label; terminal outbox cleanup scrubs payloads. **No new invariant is added: I1–I15 remain preserved**; no config, schema, unit, model, host, or voice changes | A compromised owner account can create/list/delete aliases and resume declared trusted sessions/aliases in the current trusted project, which is within owner authority; alias collisions and cross-project attempts fail closed static; switch markers are informational Telegram-only text through the existing durable outbox and are not actions/state, and ambiguous informational delivery may duplicate after timeout as documented for all outbox notices; deployed on the target host in the 2027-01-02 P1.7 release (`d1f1e43`/schema v10) with alias/marker pilot checks completed. |
| Full-session reverse mirror leaks content, mirrors partial/empty assistant text or Telegram-originated final answers twice, uses unbounded origin lookup, exfiltrates an unavailable/wrong session, or stores/logs payloads | ADR-0008 / Issue #136 extends P1.5: mirroring active for any bound safe session in both pult and bridge (disabled only unbound; paused semantics unchanged); selection only `type=user` + `type=assistant`, fresh bootstrap newest mirrorable without history, existing `bridge_cursors` metadata unchanged (no schema migration/config field); user text/images keep existing bounds/signatures/echo skip; assistant uses `assistant_text()` text-only, `finish` absent partial blocks cursor and stops cycle for retry, finalized empty/tool-only skips/advances, finalized text HTML-escaped/chunked ≤4000 UTF-16 with distinct `<i>└─ Ответ из <label>.OpenCode.TUI</i>` last-chunk signature (no assistant images); nearest preceding user origin dedupe skips all assistant entries after Telegram-origin user prompts (daemon prompt ID/marker/legacy) so outbox final answers are delivered once, while TUI-origin finalized assistant text mirrors once (tool entries with text mirrored, empty/tool-only skipped); bounded message pagination (`limit` ≤200, order on first page only, cursor pages omit order and keep same optional type, opaque cursor) with max 4 message pages + 4 older origin-lookup pages on the same unfiltered cursor chain retaining only user nodes per cycle, unknown/orphan origin fail-safe skipped static reason+cursor advance, transient lookup errors back off retaining cursor; exact trusted project `location.directory` check, 404/archived/mismatch/invalid pause with one static notice no spam/auto-switch, resume only successful `/resume`/`/new`/`/mode`, transient errors backoff without pause; direct best-effort sends never outboxed; logs static kinds/reasons/counts/IDs/status only, no content/caption/base64/signature/path/token; `SessionMessage`/`SessionFile` `Debug` and Telegram `send_photo` validation/error scrubbing redact payloads; `[bridge]` fail-fast config errors never echo raw values; I1–I15 preserved | Owner-authorized bound-session content may be forwarded to the owner's private chat; direct best-effort mirror can duplicate at-least-once or lose a message on crash, and bounded pagination may fail-safe skip an assistant whose origin lies beyond the bound instead of duplicating a Telegram answer; unavailable session pauses until explicit resume; Issue #136 host deploy pending owner local-admin window, P1.8 must include expanded mirror security review; no auto-switch and no schema/config/model/unit/hardening changes. |
| Leaked workflow token or malicious dependency | Least-privilege `permissions: contents: read`, pinned action SHAs, Dependabot, protected `main`, no `pull_request_target` | Review dependency and workflow changes carefully. |
| Local database or config read by another user | Service-user-only directory (`0700`), database (`0600`), config and credentials inaccessible to agent user | Backups must preserve restrictive permissions. |

## 6. OpenCode permission baseline

The following rules are the starting point for the agent OS user; the last matching rule wins. They
are a usability and defense-in-depth layer, **not** the security boundary — the OS user or container
is. Effective behavior must be verified with real tool calls on a test repository.

```jsonc
"permissions": [
  { "action": "read",  "resource": "*",        "effect": "allow" },
  { "action": "read",  "resource": "*.env",    "effect": "deny"  },
  { "action": "read",  "resource": "*.env.*",  "effect": "deny"  },
  { "action": "edit",  "resource": "*",        "effect": "ask"   },
  { "action": "shell", "resource": "*",        "effect": "ask"   },
  { "action": "shell", "resource": "git status *", "effect": "allow" },
  { "action": "shell", "resource": "git push *",   "effect": "deny"  },
  { "action": "external_directory", "resource": "*", "effect": "deny" },
  { "action": "opencode_api", "resource": "*", "effect": "deny" },
  { "action": "execute",      "resource": "*", "effect": "deny" }
]
```

The non-secret production template lives in
[`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json). Verified in the
[OpenCode 2.7.0 API spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md) (2026-12-29) and, for the
baseline including `*.env.*`, in the
[bubblewrap sandbox verification](isolation/2026-12-29-bubblewrap-sandbox.md) (2026-12-29): top-level
config `permissions` are appended after each agent's own rules, so the last matching rule wins, and
`GET /api/agent?location[directory]=<project>` shows the effective list (after the project location
is initialized). In the bubblewrap dev sandbox, real tool calls confirmed that `*.env` and `*.env.*`
deny block reading `.env` and `.env.local` without returning content, `edit` and `shell` prompt with
`ask`, `git status *` is allowed, `git push *` is denied without a prompt, `external_directory` denies
file-tool reads outside the project, and `execute` deny removes Code Mode end-to-end. Target-host
Gate G1 verification (2026-12-29) confirmed OS users/ACLs/systemd isolation, the effective baseline,
and live tool calls with test-only credentials and a mock provider; see the
[target-host verification report](isolation/2026-12-29-target-host-verification.md). The
2.7.0-specific actions:

- `opencode_api`: live-verified `allow`, `ask`, and `deny`. The default `build` agent policy is
  `* allow`, so the agent can call curated `opencode:///api/...` routes (reads, prompt/interrupt,
  form reply, and similar) without a prompt. `opencode://` blocks permission-reply `POST` and
  session-permission `PATCH`, so the agent cannot self-approve or rewrite its policies (the server
  injects credentials after the script hands the request over). Still enforce `deny` or a
  deliberately confirmed `ask`; the baseline uses `deny`. Phase 1.2 bubblewrap verification also
  confirmed that with a temporary session-level `execute: allow` (baseline `execute` deny otherwise
  removes Code Mode) `fetch("opencode:///api/info")` is rejected with
  `Permission denied: opencode_api` while the baseline `opencode_api: deny` stays in force.
- `execute`: an action-name gate for Code Mode. Phase 1.2 bubblewrap verification exercised the
  baseline `execute: deny` end-to-end: the `execute` tool was absent from the advertised tool list,
  a forced call failed with `No tool named "execute" is currently available`, and no permission
  request was emitted. If `execute` is denied, Code Mode is unavailable and the codemode tools become
  direct tools guarded by their own policies; the baseline denies `execute`. Verified on the target
  host with the deployed config (Gate G1, 2026-12-29); re-verify after config or OpenCode version
  changes.
- `external_directory`: live-verified for file tools (`read`, `edit`, `write`) using the parent
  directory glob as the resource (for example `/home/test/*`). A shell command with an external file
  argument (`cat /home/test/outside.txt`) did **not** trigger it in the spike. OS users and ACLs
  remain the real boundary.
- `reject`: live-verified to cancel every pending permission request in the session, so the UI and
  state must clear or reject sibling confirmation buttons. Phase 3.1 implements the Telegram flow:
  the full command from `resources[0]` is shown (or sent as a document before buttons when longer
  than the safe message budget), the action, directory, all resources, metadata, and `save[]`
  preview are HTML-escaped, `always` shows the exact `save[0]` rule before confirming, reject
  clears sibling permission actions/keyboards, expiry auto-rejects once, and stale keyboards are
  removed via `editMessageReplyMarkup`. Saved rules are project-scoped, listed by
  `GET /api/permission/saved`, and removable with `DELETE`.
- Forms (spike §10): `POST /api/session/{id}/form/{formID}/reply` with `{"answer": {...}}` and
  `DELETE /api/session/{id}/form/{formID}?message=...` return `204`; a second reply/cancel after
  settlement returns `409 FormAlreadySettledError`. Phase 3.2 implements the Telegram form flow:
  active-run-only `form.created`, full escaped content or document-before-controls, one-time TTL
  option/Cancel actions, durable multi-field answers, free-text routing for allowing fields, one
  `reply_form`/`cancel_form` per claimed form, expiry cancellation, and settlement-event cleanup;
  fail-closed delivery failures and 409 races are handled without automatic retries.
- Startup/reconnect reconciliation (Phase 4.3.1): `GET /api/session/{id}/permission` and
  `GET /api/session/{id}/form` list session pending requests (`{data:[...]}`). The daemon uses
  these reads for relevant sessions as a fail-safe reconciliation pass; it does not auto-approve
  or auto-answer, and read failures/malformed responses never invalidate local confirmations or
  trigger backend decisions. The [architecture §5.10](architecture.md#510-recovery-part-2-open-confirmation-reconciliation-phase-431)
  describes ordering and edge cases.

Command templates are convenience, not a boundary. Do not use `--auto`. Confirm that no
auto-approval mode or environment variable silently bypasses the rules.

## 7. Deployment checklist

Before connecting a production bot to real projects:

- [ ] `opencode serve` binds `127.0.0.1` only and uses a unique password stored as a systemd credential.
- [ ] Bot token and OpenCode password are not readable by the agent OS user.
- [ ] Allowlist contains only the owner's numeric Telegram user ID; the bot cannot be added to groups
      (BotFather setting).
- [ ] Telegram bot token is revoked immediately if it ever appears outside its credential file.
- [ ] SQLite directory is `0700`, database is `0600`, and the daemon runs as its own OS user with a
      dedicated systemd unit.
- [ ] `isolation-check` has been run on the target host with recorded evidence (Gate G1 isolation is
      closed on the target host as of 2026-12-29; see the
      [target-host report](isolation/2026-12-29-target-host-verification.md) and the
      [bubblewrap dev sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md); the Phase 1.3 live
      run with a test bot token and mock provider passed on 2026-12-29; repeat for the production
      host configuration).
- [ ] OpenCode rules were exercised on the target host with real edit/shell permission events,
      including `git push` and `*.env`/`*.env.*` denial (target-host and dev-sandbox checks passed
      2026-12-29 with a mock provider).
- [ ] Effective agent policies were checked via `GET /api/agent`, including `opencode_api`,
      `execute`, and `external_directory` deny/ask rules.
- [ ] Saved permission rules (`GET /api/permission/saved`) were reviewed and stale project-scoped
      rules removed.
- [ ] Rollback path exists (separate git worktree or filesystem snapshot).
- [ ] Confirmation TTL and stale-message threshold are configured and tested; the >24-hour offline
      gap notice reaches only allowlisted private chats through the outbox.
- [x] `ghost-linkd.service` uses `Type=notify`, `NotifyAccess=main`, `WatchdogSec=60`, keeps
      `Restart=on-failure`, uses `ProtectHome=read-only` (not `true`) for trusted project paths
      under `/home` with `/home` non-writable and owner home/SSH protected by OS permissions/ACLs,
      keeps all other hardening lines, passes `systemd-analyze verify`, and dry/live checks confirm
      `READY=1`/watchdog pings, graceful SIGTERM shutdown, and clean-stop no-restart (verified on
      the target host 2026-12-31).
- [x] `opencode.service` sets `SuccessExitStatus=143` so a requested stop is clean
      (`inactive`/`Result=success`/`ExecMainStatus=143`, no `reset-failed`), `systemd-analyze
      verify` passes, restart returns `active`+`enabled`, and health stays intact (HTTP 401);
      applied on the target host 2026-12-31 (Issue #82; root-only backup
      `/var/backups/ghostlink-4/opencode.service.pre-success-exit`), all other lines/hardening
      unchanged.
- [x] Live checks confirm an unclean restart sends one content-free outbox notice to allowlisted
      private chats and a clean stop sends none; `systemd-inhibit` sleep inhibition was verified
      under the `ghostlink` service user as a sanitized honest denial (`exit_code=Some(1)`, no
      sleep lock, runs unaffected, hardening unchanged; accepted honest-denial policy, no broad
      polkit exception). An optional future narrow polkit exception would require security review
      and live verification.
- [x] Incoming image attachments were live-verified on the target host on 2026-12-31 (deployed
      main `4b5f4a1`, schema v9): real OpenCode Go photo prompt with outbox delivery, real
      permission Once flow, metadata-only SQLite, 0 base64/data URLs in the journal, and the
      owner's local TUI bridge images both directions; see the
      [image attachments live report](isolation/2026-12-31-image-attachments-live.md).
- [x] Before enabling/deploying PDF support, verify `poppler-utils` is installed and `pdftotext -v`
      runs under the hardened `ghostlink` service user (`sudo -u ghostlink pdftotext -v`); no
      automatic install is performed, and a missing binary yields the static PDF extraction refusal.
      Verified on the target host 2027-01-02 (P0.1): `pdftotext` 26.12.0 executable/working as
      `ghostlink` under service hardening; see the
      [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).
- [ ] Before enabling voice transcription on a production host, explicitly configure `[voice]
      transcription_model = "<provider>/<model>"` for an enabled audio-capable chat or transcription
      model verified in the location-scoped catalog, live-verify synthetic Ogg/Opus audio through the
      experimental transcription endpoint, and confirm logs/SQLite contain no transcript, audio,
      base64, file IDs, or tokens; production remains disabled until then, and no local STT is added.
      P0.1 (2027-01-02) temporary voice probe failed and voice was postponed: config was reverted to
      pre-media without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`) and voice remains
      disabled/not live-verified; explicit opt-in and a separate live gate are still required.
- [x] P1.7 host execution completed 2027-01-02 on release `d1f1e43`/schema v10: verified pre-v10
      backup, pilot/schema-v10/legacy-decode checks, cutover/fallback/reboot health checks, and
      sanitized evidence in the [P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md); model
      `opencode-go/deepseek-v4.1-flash`, no `--auto`, 10-rule baseline, and hardening unchanged;
      voice remains disabled with no `[voice]`.
- [ ] P1.8 final security gate (I1–I15) with updated repo/host evidence remains pending before
      declaring cutover security-complete.
- [ ] `[rate_limits]` values were reviewed (defaults 20/30, 12/12, 5/5 per minute; capacities
      1–1000 and refills 1–10,000/min), `--check-config` passes, and the file + restart rollback
      path (`enabled = false`) is understood.
- [ ] Logs were sampled and contain no message text, prompts, tokens, or real user IDs beyond what is
      operationally required.
- [ ] OpenCode version is pinned and contract tests pass.

## 8. When a security review is required

Run the `security-check` skill (and `isolation-check` where relevant) for any change touching:

- allowlist, personal-chat filtering, callback authorization, confirmation UX, or TTL handling;
- OpenCode permissions, OS users, file modes, systemd units, environment variables, or secrets;
- persistence of updates, runs, pending actions, or outbox retries;
- logging, error reporting, or message rendering of untrusted content;
- CI workflows, branch rulesets, dependencies, or release automation;
- a new network endpoint or external service.

## 9. Out of scope

- Vulnerabilities in Telegram, OpenCode, Cloudflare, the OS, or the model provider itself (report them
  upstream).
- An attacker with root/physical access to the laptop or control of the owner's unlocked Telegram
  session beyond the deny/confirmation limits above.
- The correctness or safety of code the owner explicitly approved the agent to run.
