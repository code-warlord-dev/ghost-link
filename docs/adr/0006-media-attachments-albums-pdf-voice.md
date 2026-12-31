# ADR-0006: Media attachments for albums, PDF, and voice

- **Status:** Accepted
- **Date:** 2026-12-31
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#91](https://github.com/code-warlord-dev/ghost-link/issues/91),
  [#88](https://github.com/code-warlord-dev/ghost-link/issues/88),
  [PR #90](https://github.com/code-warlord-dev/ghost-link/pull/90),
  [OpenCode media attachments spike](../spikes/2026-12-31-opencode-media-attachments/README.md),
  [ADR-0004](0004-direct-opencode-api-backend.md), [Architecture](../architecture.md),
  [Security model](../security.md)

## Context

GhostLink currently supports one validated image attachment per Telegram message (Issue #33):
one photo or JPEG/PNG/WebP image document up to 10 MiB with an optional caption, safe metadata in
SQLite schema v9 `attachment_json`, and transient bytes only in the loopback OpenCode prompt. The
owner requested expanding this to multi-image albums, PDF documents, and voice messages. The
[2026-12-31 OpenCode 2.7.0 media attachments spike](../spikes/2026-12-31-opencode-media-attachments/README.md)
established the constraints:

- **OpenCode image albums.** `POST /api/session/{sessionID}/prompt` accepts an ordered `files`
  array with no schema count limit; the spike accepted and forwarded up to 50 files in order. The
  runtime enforces a decoded per-file limit of 20,971,520 bytes (20 MiB), but does not validate
  declared MIME, magic bytes, or filenames, and echoes full inline base64 in responses, messages,
  and events.
- **OpenCode PDF.** OpenCode has no local PDF text extraction and does not validate PDF magic. A
  raw PDF `file` part reaches the provider only when the selected model declares `pdf` input; the
  production OpenCode Go model `opencode-go/deepseek-v4.1-flash` does not declare PDF input, so it
  receives an error string instead. Invalid, empty, and non-PDF bytes are accepted or dropped
  without reliable rejection.
- **OpenCode audio and voice.** Prompt audio files (`audio/ogg`, MP3, WAV) are accepted, stored,
  and echoed, but are never delivered as audio to an OpenAI-compatible chat-completions provider
  and are not transcribed automatically. A separate experimental
  `POST /api/experimental/generate/transcription` endpoint exists and sends `input_audio` only
  when explicitly configured with a `type: "transcription"` model or an audio-capable chat model;
  it performs no magic validation, and real-model behavior was not verified by the spike.
- **Telegram media.** Albums arrive as multiple message updates sharing a `media_group_id`, often
  in adjacent polls. Telegram voice messages are Ogg/Opus; `audio` messages are music files, not
  voice notes. All media are untrusted input from the owner's account.

Doing nothing would leave albums split or refused, and would continue refusing PDF documents and
voice messages. Relying on OpenCode for validation, extraction, or transcription would accept
unvalidated or silently dropped input and, for PDF and voice, would not reach the configured model
at all.

## Decision

1. **Accept three independently bounded media paths after allowlist/private-chat admission:**
   multi-image albums, single PDF documents with local text extraction, and single voice messages
   with explicitly opted-in transcription. Each path is implemented and reviewed in a separate
   atomic Issue/PR in the order albums, PDF, voice. SQLite schema remains **v9** with no SQL
   migration; `attachment_json` gains a backward-compatible v2 JSON list representation.

### 1. Multi-image albums

- **Scope and grouping.** Telegram media groups (`media_group_id`) contain 1–10 image items:
  photos (existing deterministic largest `PhotoSize` selection) or JPEG/PNG/WebP image documents.
  Any PDF, voice, audio, video, sticker, animation, other document, malformed item, or unsupported
  media in a media group causes an atomic polite refusal of the whole group in this phase; no
  partial prompt is sent.
- **Bounded collection window.** Items are grouped by chat and `media_group_id` across adjacent
  polls with a **750 ms idle debounce** measured from the latest item and a **3 s absolute maximum**
  measured from the first item. The group flushes immediately when it reaches 10 items or when a
  non-album message from the same chat is admitted for handling; pending groups for that chat are
  deterministically flushed before that message is dispatched. The exact parameters are fixed
  policy constants.
- **Inbox and restart safety.** Every update is still written to `inbox` before its Telegram offset
  is acknowledged (invariant I9); duplicate `update_id` values remain ignored. Collection state is
  in memory only. After a restart, incomplete or uncertain album rows are never auto-dispatched or
  replayed: they follow the existing I6 no-automatic-replay rule and are reported/resolved without
  sending an OpenCode prompt automatically.
- **Ordering and atomic dispatch.** Album items are ordered deterministically by Telegram
  `message_id` ascending. At dispatch (fresh, confirmed stale, or queued), all items are downloaded
  and validated before exactly one no-retry OpenCode prompt call. Each image is at most **10 MiB**
  and the total decoded album size is at most **30 MiB**; any missing, oversized, malformed,
  mismatched-magic, or failed download refuses the entire album politely with no OpenCode call and
  no automatic retry.
- **OpenCode prompt files.** The adapter policy constant `MAX_PROMPT_FILES` is updated from **8 to
  10** (OpenCode itself has no count limit up to the 50 tested by the spike). Images are sent as
  one ordered `files` array of transient `data:image/<mime>;base64,...` entries with safe canonical
  names; the adapter revalidates count, MIME, magic, base64, size, and names before the single
  network call.
- **Prompt text.** Non-empty item captions are combined in deterministic item order (for example
  separated by blank lines); if no item has a caption, the static fallback is
  `Please analyze the attached images.` Captions never execute slash commands and bypass free-text
  form routing.
- **Persistence.** Schema v9 `attachment_json` uses a **v2 JSON list** of safe per-item metadata
  (`kind`, `file_id`, MIME, optional bounded `file_size`, sanitized `file_name`, and bounded
  `duration_secs` for voice) while remaining backward-compatible with existing v9 single-image
  object decoding (a legacy object decodes as a one-item list). No SQL migration is performed; the
  health-check expected schema remains 9. Stale, busy Queue/Interrupt, and queued paths carry only
  this safe metadata; stale confirmations show full captions and per-item metadata summary without
  file IDs or filenames, and downloads happen only at dispatch. Bytes, base64/data URLs, captions
  beyond existing text storage, extracted text, and transcripts are never stored in SQLite and are
  redacted from `/Debug`.

### 2. PDF documents

- **Scope.** Only single non-album `message.document` messages whose MIME is exactly
  `application/pdf` are supported. Albums containing PDF are refused atomically under the album
  rule above. Metadata validation requires a bounded `file_id`, exact MIME, sanitized safe filename,
  and size at most **10 MiB**; oversized reports are refused without calling `getFile`.
- **Download and local validation.** Download occurs only after admission and at fresh, confirmed
  stale, or queued dispatch, using the existing validated relative path, disabled redirects, 30 s
  timeout, streaming cap, and zero-byte rejection. The downloaded payload must be non-empty, at
  most **10 MiB**, and start with the `%PDF-` magic signature; anything else is refused politely
  with no OpenCode call and no retry.
- **Bounded local extraction.** Validated PDF bytes are written to a service-private temporary file
  (mode `0600`) and processed with `pdftotext` using a fixed argument vector and **no shell**, for
  example `pdftotext -q -enc UTF-8 -f 1 -l 100 <temp.pdf> -`, with a minimal/cleared environment
  and a **10 s timeout** (kill/reap on timeout). Extraction covers only the **first 100 pages** and
  is capped at **100,000 characters** of extracted text per prompt; when either cap is reached, a
  fixed truncation marker is appended. Temporary files are removed on every path.
- **Errors and refusals.** Encrypted/password-protected, unreadable/corrupt, timed-out, non-zero
  exit, or empty/whitespace-only extraction results produce a static polite refusal with no
  OpenCode call and no automatic retry.
- **Prompt text and persistence.** Extracted text is transient only. It is combined with the
  optional caption (or static fallback `Please analyze the attached PDF document.`) into the
  prompt text with a fixed delimiter and sent once to OpenCode; it is never written to SQLite,
  logs, or `/Debug`. Stale, busy, and queued paths persist only safe PDF metadata and extract at
  dispatch; stale confirmations show caption and metadata summary without file IDs or filenames.
- **Raw PDF rejected by default.** Sending raw PDF as prompt `files` is rejected: OpenCode performs
  no local extraction and the production OpenCode Go model lacks `pdf` input. Enabling raw
  pass-through later would require a model-capability check, explicit provider verification, and a
  new/amended ADR.
- **Runtime dependency.** PDF support requires `poppler-utils` (`pdftotext`) on the deployment host.
  The deployment check must verify `pdftotext` is installed and executable under the service
  hardening before enabling PDF support; if unavailable, PDF messages receive the static refusal
  and no OpenCode call. The dependency is documented in deployment/runbook and health-check notes.

### 3. Voice messages

- **Scope and validation.** Only Telegram `voice` messages (Ogg/Opus) are supported. `audio` music
  files and other media remain unsupported static refusals. Metadata validation requires a bounded
  `file_id`, optional sanitized filename, **duration 1–300 s**, and size at most **10 MiB**;
  invalid durations, zero-byte, oversized, or malformed metadata are refused without download.
  Downloaded bytes must be at most 10 MiB and match Ogg/Opus magic (`OggS` at the start and
  `OpusHead` within the bounded header, first 64 bytes); mismatches are refused with no additional
  backend call and no retry. Audio bytes are never sent as prompt `files`.
- **Explicit opt-in configuration.** Transcription is enabled only by explicit configuration
  `[voice] transcription_model = "<provider>/<model>"`. When unset or empty, every voice message
  receives the static polite refusal `Voice messages are not enabled.` (voice not enabled) with no
  download, transcription, OpenCode prompt, or retry.
- **Model validation before transcription.** Before any transcription call, GhostLink reads the
  location-scoped catalog `GET /api/model?location[directory]=<trusted project>&types=chat` for the
  current trusted project (URL-encoded exact trusted path) and requires an exact enabled match for
  the configured `provider/model` whose `type` is `chat` or `transcription` and whose
  `capabilities.input` includes `audio`. Unset, missing, disabled, wrong-type, non-audio, or
  catalog-error states produce a static refusal with no transcription call, prompt, run, or retry.
- **Transcription boundary.** Transcription uses only the experimental OpenCode endpoint
  `POST /api/experimental/generate/transcription` with the configured model and a transient base64
  Ogg/Opus payload; no transcript or base64 is persisted or logged. The request is single-attempt
  with no automatic retry. The response must be `{data:{text}}` with trimmed, non-empty text of at
  most **20,000 characters**; unsupported, transport/API/model error, malformed, empty, or overlong
  results produce a static polite refusal with no prompt/run and no retry. Base64 exists only
  transiently in memory and the loopback request body.
- **Transcript handling.** Validated transcript text becomes transient prompt text, is never
  written to SQLite (including `prompt_text` and queued rows), logs, or `/Debug`, and is treated as
  plain text: it never executes slash commands, even if it starts with `/`, and voice messages
  bypass command/form routing like other attachments. Stale, busy, and queued paths carry only
  safe metadata and perform download plus transcription once at dispatch; failures after dispatch
  get the static refusal/no-retry behavior.
- **Accepted experimental risk and dependency policy.** The experimental endpoint is explicitly
  accepted with opt-in configuration; its API may change, real-model transcription behavior was
  not verified by the spike, and production configuration remains disabled until the owner
  configures an audio-capable/transcription model and completes live verification with synthetic
  audio. No local speech-to-text engine or Whisper dependency is added in this phase.

### 4. Cross-cutting security, privacy, and recovery rules

- Allowlist by numeric `from.id` and private-chat admission run first for every update; strangers,
  groups, supergroups, and channels are dropped silently before parsing, download, extraction,
  transcription, inbox mutation, or reply.
- No download, PDF extraction, or voice transcription occurs before admission or before fresh,
  confirmed stale, or queued dispatch. One active run per session remains enforced; busy sessions
  offer Queue / Interrupt and send; confirmations remain one-time, user/chat/kind-bound, and
  TTL-bounded; prompt/extraction/transcription failures never retry or replay automatically.
- Stale confirmations show the full caption(s) and per-item metadata summary without file IDs or
  filenames, use the existing full-document-before-buttons rule for long content, and download
  only after Send anyway. Discard and expiry never download or process media.
- Unsupported/malformed/oversized media receive static polite refusals in admitted private chats;
  raw errors scrub tokens, file IDs, raw URIs/data URLs, filenames, and backend descriptions. Logs
  contain only identifiers, static kinds/statuses, MIME types, counts, byte counts, and character
  counts.
- SQLite schema remains v9 with safe metadata only; the generalized invariant **I13** covers all
  media attachments (admission, bounded metadata, local magic validation, bounded local PDF
  extraction, transient content, metadata-only v9 persistence, static logs/refusals, no automatic
  retry) and a new invariant **I14** covers opt-in voice transcription (explicit
  `[voice] transcription_model`, location-scoped model validation, experimental endpoint bounds,
  20,000-character transient transcript, no local STT, no persistence/logging). The implementation
  PRs update `docs/security.md` and add tests for both invariants.
- Local TUI bridge parity for albums/PDF/voice is outside this repository and is tracked as an
  operational follow-up after the daemon PRs.

### 5. Limits summary

| Media path | Allowed input | Item limit | Group/total limit | Processing limit |
| --- | --- | --- | --- | --- |
| Image album | 1–10 photos or JPEG/PNG/WebP image documents | 10 MiB decoded | 10 items, 30 MiB decoded total; 750 ms idle debounce, 3 s max wait | `MAX_PROMPT_FILES = 10`; ordered `files`; one atomic no-retry prompt |
| PDF document | Single `application/pdf` document | 10 MiB; sanitized filename; `%PDF-` magic | Not allowed in albums | `pdftotext` fixed argv/no shell, 10 s timeout, first 100 pages, 100,000 chars + truncation marker; one prompt |
| Voice message | Single Telegram `voice` (Ogg/Opus) | 10 MiB; 1–300 s; `OggS` + `OpusHead` | Not allowed in albums; `audio` unsupported | Experimental transcription, explicit opt-in, validated model, max 20,000 chars trimmed; one prompt |

### 6. Out of scope

Mixed/PDF/voice albums, voice in albums, `audio`/music files, video and other media, OCR for
scanned/image-only PDFs, raw PDF/audio prompt files, outbound bot PDF/voice/album attachments, and
the optional Phase 5 Cloudflare heartbeat are out of scope for this decision and its implementation
PRs.

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Raw PDF/audio prompt `files` pass-through | OpenCode 2.7.0 does not extract PDF text, lacks reliable magic/MIME validation, and the production model (`opencode-go/deepseek-v4.1-flash`) lacks `pdf` input; prompt audio is never delivered to OpenAI-compatible chat completions and is not transcribed. It would fail silently or produce provider-specific errors. |
| Local Whisper or another local STT engine | Adds model/runtime/disk/CPU/GPU dependencies and another untrusted input pipeline; the owner explicitly requested the experimental OpenCode transcription endpoint with explicit opt-in for this phase. A future local STT engine requires a new ADR and live verification. |
| Cloudflare Worker or Open WebUI for media handling/transcription | Adds an external service and public/inbound surface, conflicts with the outbound-only transport and direct OpenCode API decisions (ADR-0004, ADR-0005), and introduces extra secret/data handling outside the daemon boundary. |
| Unbounded albums or relying on OpenCode's count limit | OpenCode has no schema count limit (accepted up to 50 in the spike) and no total-size or per-message count policy; unbounded albums risk memory/context blowup and ambiguous partial failures. GhostLink bounds 10 items/30 MiB and one atomic prompt. |
| Bumping the SQLite schema for a new attachment table/columns | Would require a new migration and health-check expected-schema change for a metadata shape that fits existing nullable `attachment_json` columns. A v2 JSON list with backward-compatible decoding of the v9 single-image object keeps schema 9 and preserves existing rows. |

## Consequences

### Positive

- The owner gets bounded albums, local PDF-to-text support, and optional voice transcription with
  clear static refusals and no silent partial prompts.
- All media remain untrusted input validated locally before any OpenCode call; bytes, extracted
  text, and transcripts stay transient and out of SQLite/logs/Debug.
- No SQL migration is needed: schema stays v9, existing single-image rows decode unchanged, and
  the health-check expected schema remains 9.
- Voice and PDF remain disabled/refused when their dependencies or explicit configuration are
  absent, preserving conservative defaults.

### Negative

- PDF support adds the `poppler-utils` runtime dependency and subprocess/temp-file handling
  (fixed argv, timeout, output caps, cleanup) that must be reviewed and deployed carefully.
- Voice support depends on an experimental OpenCode endpoint whose behavior may change; it stays
  disabled until explicit configuration and live verification with a real model.
- PDFs are text-only (no OCR, first 100 pages/100,000 chars), albums are capped at 10 images/30 MiB
  and incur 750 ms–3 s collection latency, and mixed/PDF/voice albums and music files remain
  unsupported.
- Transcripts are never persisted, so stale/queued voice messages must re-download and
  re-transcribe once at dispatch and may fail there with a static refusal and no retry.

### Follow-up

- Open a separate atomic implementation Issue/PR for **albums**: media-group collection/debounce,
  atomic validation/30 MiB/10-file limits, `MAX_PROMPT_FILES` 8→10, `attachment_json` v2 list with
  legacy decoding, stale/busy/queued metadata, captions/fallback, security tests for I13, and
  documentation updates (schema stays v9).
- Open a separate atomic implementation Issue/PR for **PDF**: `%PDF-` magic, bounded `pdftotext`
  fixed argv/no shell/10 s/first 100 pages/100,000 chars/truncation marker, static refusal paths,
  `poppler-utils` deployment check, tests, and docs.
- Open a separate atomic implementation Issue/PR for **voice**: `[voice] transcription_model`,
  unset refusal, location-scoped catalog validation with audio capability, experimental
  transcription endpoint bounds, 20,000-char transient transcript, no persistence, tests, I14,
  and live-verification gate before enabling production config.
- After those merges, track local TUI bridge parity (outside this repository) operationally and
  perform final deployment/live verification with synthetic media, including `poppler-utils`
  verification and explicit voice config opt-in. Do not enable voice production config until live
  verification passes.
- Keep Phase 5 optional/not implemented and avoid unrelated scope; any change to these decisions
  requires a new/amended ADR.

## References

- [Issue #91: ADR-0006 media attachments](https://github.com/code-warlord-dev/ghost-link/issues/91)
- [OpenCode 2.7.0 media attachments spike](../spikes/2026-12-31-opencode-media-attachments/README.md)
  and [15 sanitized fixtures](../spikes/2026-12-31-opencode-media-attachments/fixtures/)
- [Issue #88](https://github.com/code-warlord-dev/ghost-link/issues/88) and
  [PR #90](https://github.com/code-warlord-dev/ghost-link/pull/90)
- [ADR-0004: Direct OpenCode V2 HTTP API backend](0004-direct-opencode-api-backend.md)
- [Architecture](../architecture.md), [Security model](../security.md), and
  [Image attachments live report](../isolation/2026-12-31-image-attachments-live.md)
- [Telegram Bot API](https://core.telegram.org/bots/api) and `pdftotext(1)` (`poppler-utils`)
