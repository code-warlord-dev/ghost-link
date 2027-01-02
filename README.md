<div align="center">
  <img src="assets/ghostlink-cover.webp" alt="GhostLink — Your local AI agent. In your pocket." width="100%">

  <img src="assets/logo.svg" alt="GhostLink logo" width="112" height="112">

# GhostLink

  **Your local coding agent, in your pocket — without opening a port.**

  [![CI](https://img.shields.io/github/actions/workflow/status/code-warlord-dev/ghost-link/ci.yml?branch=main&style=flat-square&label=CI&logo=githubactions&logoColor=white)](https://github.com/code-warlord-dev/ghost-link/actions/workflows/ci.yml)
  [![License](https://img.shields.io/github/license/code-warlord-dev/ghost-link?style=flat-square&label=license&color=2ea44f&logo=opensourceinitiative&logoColor=white)](LICENSE)
  [![Status](https://img.shields.io/badge/status-pre--alpha-f97316?style=flat-square)](docs/roadmap.md)
  [![Commits](https://img.shields.io/badge/commits-Conventional%20Commits-fe5196?style=flat-square&logo=conventionalcommits&logoColor=white)](CONTRIBUTING.md#commits-and-pr-titles)
  [![Security](https://img.shields.io/badge/security-policy-2ea44f?style=flat-square&logo=github&logoColor=white)](SECURITY.md)

  [![Rust](https://img.shields.io/badge/target-Rust%202024-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
  [![SQLite](https://img.shields.io/badge/state-SQLite-003B57?style=flat-square&logo=sqlite&logoColor=white)](https://www.sqlite.org/)
  [![Telegram](https://img.shields.io/badge/control-Telegram%20Bot%20API-26A5E4?style=flat-square&logo=telegram&logoColor=white)](https://core.telegram.org/bots/api)
  [![OpenCode](https://img.shields.io/badge/agent-OpenCode-111827?style=flat-square)](https://opencode.ai/)
  [![Linux](https://img.shields.io/badge/host-Linux%20%C2%B7%20systemd-FCC624?style=flat-square&logo=linux&logoColor=black)](https://systemd.io/)
</div>

> [!NOTE]
> **Pre-alpha.** Repository governance, security baseline, documentation, CI, fail-fast
> configuration, redacted logging, sandbox templates with bubblewrap dev-sandbox checks, a
> long-polling Telegram runtime with SQLite schema v10 persistence in repository code (inbox, chat
> state including the selected trusted project, runs, pending actions, pending forms, queued
> prompts, durable outbox, runtime state, nullable attachment metadata, and schema v10 metadata-only
> chat modes, session aliases, and session-aware bridge cursors) and a single-instance lock, a pure
> run state machine, and a thin OpenCode
> HTTP/SSE adapter are in
> place. The daemon connects to OpenCode for `/projects`, `/project <name>`, `/new`, `/sessions`,
> `/resume <alias|session-id>`, `/alias <name> [session-id]`, `/aliases`, `/unalias <name>`,
> `/models`, `/model <provider/model[#variant]>`, `/variant <name>`,
> text and image prompts, `/status`, and
> `/cancel` (`/stop`), with busy-session Queue / Interrupt-and-send inline buttons, one-time TTL
> pending actions, local queued prompts, SSE reconnect/reconciliation, final answer delivery with
> safe Markdown→HTML formatting, code-fence-preserving splitting, and `sendDocument` fallback for
> very long output, plus **OpenCode permission confirmations with one-time TTL buttons** (Once /
> Always / Deny, exact Always-rule preview, full command/document-before-buttons, reject sibling
> clearing, expiry auto-deny, and stale keyboard cleanup), **OpenCode form/question handling** (full
> form content as escaped HTML or a document before controls, option buttons, multi-field durable
> state, free-text answers, Cancel, one-time TTL actions, expiry `cancel_form` once, settlement
> event cleanup, and stale keyboard removal), **trusted work context** (project names only from
> `[projects]` config, selected-project `/new` and auto-create sessions, project-scoped `/sessions`
> and `/resume`, and richer `/status` with project/session/pending counts), and **model selection**
> (`/models` lists enabled chat models for the current trusted project, `/model
> <provider/model[#variant]>` sets the model and optional advertised variant for the verified
> current session, `/variant <name>` switches the selected model's variant or resets it with
> `default`, and `/status` shows the session model with an optional variant), **ephemeral
> streaming drafts** (throttled `sendMessageDraft` previews of
> active-run assistant text with a short sanitized tool status line, private chats only, capped at
> Telegram's UTF-16 limit and aborted before the final answer) with **native draft Stop**
> (`can_stop`/`keep_on_stop`; a `stopped_message_generation` update is authorized only from an
> allowlisted private `chat.id`, interrupts the matching active run once, clears queued prompts,
> and suppresses further drafts),
> the **durable Telegram outbox** (schema v7; replies, notices, and final answers retried after
> network loss/timeouts/5xx with bounded backoff and Telegram HTTP 429 `retry_after` honored,
> startup recovery of interrupted sends, HTML plain fallback, document-to-chunk fallback,
> deterministic final-answer dedupe, terminal payload scrubbing; action keyboards, callback
> answers, and drafts remain direct/ephemeral), **recovery part 1** (schema v8 `runtime_state`:
> admitted messages whose `message.date` is older than `timeouts.stale_message_secs` are not
> executed silently — the full original message is shown (a document before the buttons when long)
> with one-time TTL **Send anyway** / **Discard** buttons, and confirmed messages dispatch once
> through the normal path; after an offline gap over 24 hours the next successful poll reports once
> to allowlisted private chats through the outbox that Telegram may have dropped updates), and
> **recovery part 2 / open-confirmation reconciliation** (startup and SSE-reconnect session-scoped
> reads of pending OpenCode permissions/forms recover missed confirmation UI with the normal full
> content/document-before-buttons/TTL flow, clear stale local actions/forms absent server-side
> without backend decisions, preserve local progress, and fail safe on read errors with no
> automatic approvals/answers) — all mock-tested. **Current target-host state after the P1.7
> cutover on 2027-01-02:** release built from main `d1f1e43` (binary SHA256
> `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`), SQLite schema v10
> migrated from v9 with verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`;
> `ghost-linkd.service` enabled+active as the sole poller, `opencode.service` enabled+active on
> loopback `127.0.0.1:4096`, owner local `ghostlink-telegram-bridge.service` inactive+disabled
> (guarded emergency-only fallback), legacy user-local OpenCode port `49374`
> stopped/decommissioned, and the owner TUI wrapper outside this repository routed to the system
> server `4096`. P1.5 manual mirror smoke and P1.6 alias/marker pilot checks completed in the
> P1.7 pilot; P1.7 host deploy/migration/cutover/fallback/reboot evidence is in the
> [P1.7 operational report](docs/isolation/2027-01-02-p17-cutover-reboot.md). Issue #136
> full-session TUI/GUI↔Telegram mirror (ADR-0008) and unconditional Telegram-origin marker in both
> modes are implemented repository-side with host deployment pending an owner local-admin window;
> P1.8 security gate (including expanded mirror review) and P2.1–P2.3 remain pending; voice stays
> disabled/postponed (no `[voice]`), the model remains `opencode-go/deepseek-v4.1-flash`, and
> hardening/no-`--auto`/10-rule baseline are unchanged.
> Ingress rate limits (Issue #117 / invariant I15:
> optional `[rate_limits]`, per-chat Message/Callback/Emergency token buckets, album one-token
> reservations, at most one static warning per chat/60 s, bounded memory maps), the scoped
> Telegram command-menu lifecycle (Issue #119 / ADR-0007 §6: positive allowlisted owner chat
> scopes only, validated implemented commands, bounded best-effort startup sync and
> graceful-shutdown clear, static logs), pult/bridge chat modes (Issue #121 / ADR-0007 P1.4:
> `/mode [pult|bridge]` default `pult`, bridge no-session guidance, daemon pipeline with
> transient `└─ Отправлено из Telegram` marker in both modes, durable outbox final answers, live
> `/status`/`/help` mode/binding/mirror fields, `/mode` in the scoped menu), P1.5 bounded reverse
> TUI→Telegram mirror (Issue #123) extended by Issue #136/ADR-0008 to full-session mirroring in
> both modes (optional `[bridge]` config, session-aware `bridge_cursors`, bounded user
> text/images with user signature/`instance_label`, finalized TUI-origin assistant text with
> distinct assistant signature, partial-assistant finish gating, bounded pagination/origin
> dedupe against Telegram-originated runs, pause/resume, Telegram `sendPhoto`, live
> disabled/active/paused state, static logs/no payload persistence),
> and P1.6 session aliases/durable switch markers (Issue #125: strict
> `/alias`/`/aliases`/`/unalias`, `/resume <alias|session-id>` resolution, exact trusted-project
> validation, safe alias/short labels, one durable outbox switch marker per successful state
> change with no prompt/model/log leakage) are implemented in repository code/tests and deployed
> on the target host in this P1.7 release (P1.1–P1.6). `scripts/health-check.py --mode
> hybrid|cutover` supports both pre-cutover/rollback and post-cutover validation (cutover
> requires sole active+enabled `ghost-linkd` and inactive+disabled user bridge). Gate G1
> isolation is closed on the target host and Phase 1
> is complete (a real Telegram dialogue with the test bot and mock OpenCode backend was verified
> on 2026-12-29). On 2026-12-30 the target host was updated to main `03df7c2` (Phase 4.4):
> `ghost-linkd` and the systemd units were installed, SQLite migrated in place from schema v6 to
> v8 preserving existing rows, and the startup plus non-interactive Gate G4 technical smoke
> passed with OpenCode 2.7.0 and the mock provider (`Type=notify`/watchdog startup, `kill -9`
> restart with one outbox crash notice, OpenCode restart SSE reconnect, watchdog timeout restart
> with notice, and graceful stop with clean marker); see the
> [Phase 4 live redeploy report](docs/isolation/2026-12-30-live-redeploy-4.md) and the earlier
> [Phase 3.4 redeploy report](docs/isolation/2026-12-29-live-redeploy-3.4.md). On 2026-12-31 the
> Gate G4 live smoke completed: an interactive owner-driven Telegram smoke (streaming drafts,
> durable outbox final answers, `/cancel`, native Stop, permission Once/Deny, form option/Cancel,
> context/models including the cold-start `/models` warm-up, stale confirmation Discard, and the
> over-24-hour offline gap notice), laptop sleep/wake recovery, and a live `systemd-inhibit` probe
> were exercised; the inhibitor request was honestly denied under the hardened service user (no
> sleep lock held, hardening unchanged). See the
> [Gate G4 live smoke report](docs/isolation/2026-12-31-gate-g4-smoke.md). On 2026-12-31 the
> production configuration was applied (Issue #74): `/etc/opencode/opencode.json` now uses the
> built-in OpenCode Go provider model `opencode-go/deepseek-v4.1-flash` with the mock provider
> removed and the 10-rule permission baseline unchanged; the OpenCode Go OAuth credential was
> imported into the agent-owned OpenCode data store (`0600` under `/var/lib/opencode` `0700`,
> necessarily readable by the `agent` process and not other OS users); the current bot token was
> kept without rotation; 8 trusted projects (7 from the owner's projects root plus the existing
> test project) were configured with ACLs and scoped git `safe.directory` entries; and enablement
> at that time was hybrid (historical; superseded by the P1.7 cutover on 2027-01-02:
> `opencode.service` is enabled+active on loopback `4096`, `ghost-linkd.service` is enabled+active
> sole poller, and the owner local bridge is inactive+disabled): `opencode.service` is enabled at
> boot and active on loopback `4096` (OpenCode 2.7.0), while `ghost-linkd.service` remained
> disabled and inactive for manual starts with the owner's local Telegram TUI bridge active and
> owning the bot by default (same-token single-poller handoff required before starting the
> daemon). See the
> [production configuration report](docs/isolation/2026-12-31-production-configuration.md).
> On 2026-12-31 the final production validation completed with the release `ghost-linkd` built
> from main `53d9304` (Issue #76 variant feature; SHA256
> `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary backup
> `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`) and the real OpenCode Go provider. Startup
> validation required switching the installed `ghost-linkd.service` from `ProtectHome=true` to
> `ProtectHome=read-only` so trusted project paths under `/home` can be traversed read-only
> (previous unit backup
> `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`; `/home` remains non-writable
> and OS permissions/ACLs protect owner home/SSH/non-trusted files; no bind mounts; all other
> hardening lines unchanged; repo template synced). With the local bridge handed off, `/help`
> listed `/variant <name>`, `/projects` listed 8 trusted projects, `/models` returned 42 models
> including `opencode-go/deepseek-v4.1-flash`, `/variant max`/`default` and `/model ...#high`
> updated `/status` (unknown `/variant turbo` was refused with bounded list `high, low, max (use
> 'default' to reset).`), a synthetic prompt returned `GHOSTLINK_REAL_OK` through the outbox, and
> a real permission card for `printf 'ghostlink-real-permission-ok\n'` was approved Once and
> delivered its answer through the outbox; `systemd-inhibit` remained honestly denied
> (`exit_code=Some(1)`, no sleep lock). Cleanup at that step: graceful stop `clean_shutdown=1`,
> active runs 0, runs 12 done + 10 aborted, outbox 50 rows all done, `queued_prompts` 0,
> `quick_check` ok, schema v8 (later updated the same day to `4b5f4a1`/schema v9; see the Issue
> #33 paragraph below); `opencode.service` enabled+active, `ghost-linkd.service`
> disabled+inactive, and the local bridge active; config still OpenCode Go/no mock and 10-rule
> permission baseline unchanged. See the
> [final production validation report](docs/isolation/2026-12-31-production-validation.md).
> Follow-up decisions and next priority (Issue #80, host verification Issue #82):
> `SuccessExitStatus=143` is installed in the target host's `opencode.service` (root-only backup
> `/var/backups/ghostlink-4/opencode.service.pre-success-exit`), closing the Issue #80 systemd
> follow-ups: `systemd-analyze verify` passed, a requested `systemctl stop opencode.service` ended
> `inactive`/`Result=success`/`ExecMainStatus=143` without `failed`/`reset-failed`, `systemctl
> start opencode.service` returned `active`/`Result=success` and remained `enabled`, and
> unauthenticated `http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact); final
> state is `opencode.service` active+enabled, `ghost-linkd.service` inactive+disabled (hybrid
> manual), and the local bridge active. The `systemd-inhibit` honest-denial policy under the
> hardened service user is accepted (no broad polkit exception; any future narrow change needs
> security review and live verification). `ghost-linkd` remains disabled/manual by hybrid design.
> **Issue #33 incoming image attachments completed and live-verified (2026-12-31):** daemon
> support merged in main `4b5f4a1` (PR #84; one photo or JPEG/PNG/WebP image document up to
> 10 MiB with optional caption, schema v9 metadata-only storage, invariant I13), and the release
> `ghost-linkd` built from `4b5f4a1` (SHA256
> `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) was deployed to the target
> host with the v8→v9 migration preserving rows (root-only backups
> `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
> `/var/backups/ghostlink-4/ghost-link.db.pre-v9`). The owner's local TUI bridge outside this
> repository was updated for images in both directions (Telegram→TUI photos/image documents and
> TUI→Telegram `sendPhoto` up to 4 images per message; 31 loopback bridge tests) and live-verified
> with no echo; the GhostLink bot was live-verified with a real synthetic-caption photo, a real
> OpenCode Go model reply delivered through the durable outbox, and a real `shell` permission
> request approved Once; logs and SQLite contain no base64/data URLs (metadata only). Final state:
> `opencode.service` enabled and active, `ghost-linkd.service` disabled and inactive (hybrid
> manual), local bridge active, schema v9. Limits at that deployment (before Issues #93/#94):
> one image per Telegram message, up to 10 MiB, JPEG/PNG/WebP only; albums were not grouped, no
> voice/PDF/other documents, and bot reports remain text/emoji (no outbound bot images). See the
> [image attachments live report](docs/isolation/2026-12-31-image-attachments-live.md). Issue
> #93 adds bounded multi-image album support, Issue #94 adds single PDF document support (up to
> 10 images / 30 MiB total; single `application/pdf` up to 10 MiB with `%PDF-` magic and bounded
> local `pdftotext` extraction), and Issue #95 adds opt-in single voice messages (Ogg/Opus up to
> 10 MiB and 1–300 s; explicit `[voice] transcription_model`; location-scoped audio-capable
> catalog validation; single-attempt experimental transcription; trimmed ≤20,000-character
> transient transcript; schema v9 unchanged with v2 metadata list). P0.1 media deploy/live
> verification on 2027-01-02 deployed release `ghost-linkd` built from main `f5d64a4` on the
> target host (`f5d64a4`/schema v9): multi-image albums and single PDF documents were
> live-verified with synthetic inputs and the durable outbox, and `pdftotext` 26.12.0 was verified
> under the hardened `ghostlink` service user. Voice was not live-verified: the owner postponed
> voice after the temporary probe failed, config was reverted to pre-media without `[voice]`
> (`640 root:ghostlink`, `voice_enabled=false`), and voice remains disabled by default and
> requires explicit owner opt-in plus a separate live gate before enabling. See the
> [P0.1 media albums/PDF live report](docs/isolation/2027-01-02-media-albums-pdf-live.md).
> On 2027-01-02 P1.7 then deployed the release from main `d1f1e43`, migrated SQLite to schema
> v10, completed the P1.5/P1.6 pilot smoke, cut over `ghost-linkd` as sole poller (owner bridge
> inactive+disabled), retired the legacy local OpenCode port `49374`, routed the owner TUI to
> loopback `4096`, and passed fallback and reboot checks; see the
> [P1.7 host cutover/reboot report](docs/isolation/2027-01-02-p17-cutover-reboot.md). P1.8
> security gate and P2.1–P2.3 remain pending. Optional Phase 5 Cloudflare heartbeat remains
> optional/not implemented. The earlier 2026-12-31 live smoke did not
> press Send anyway, reconciliation, or outbox HTTP 429 retries individually (covered by automated
> tests). No full production-readiness claim. Phase 3.4 (work context
> and models) is complete, Phase 4.1 (throttled ephemeral streaming drafts with short tool lines)
> is complete and mock-tested, Phase 4.2 (durable delivery/outbox with `retry_after`, network
> retries, startup recovery, and payload scrubbing; schema v7) is complete and mock-tested,
> Phase 4.3a (stale-update confirmation and >24-hour offline gap reporting; schema v8) is complete
> and mock-tested, and Phase 4.3.1 (startup/SSE-reconnect reconciliation of pending permissions/
> forms with stale local action/form cleanup and fail-safe reads; schema stays v9 with only
> attachment metadata columns added) is complete and mock-tested. Phase 3.3 native draft Stop is
> complete and mock-tested (schema stays v9).
> Phase 4.4 laptop/systemd operations are complete and mock-tested: a minimal dependency-free
> `sd_notify` client (`READY=1`, `STOPPING=1`, bounded `WATCHDOG=1` pings), graceful SIGTERM/SIGINT
> shutdown, best-effort `systemd-inhibit` sleep lock during active runs, a numeric
> `runtime_state.clean_shutdown` marker with one deduplicated content-free restart-after-crash
> outbox notice, and updated `Type=notify`/`WatchdogSec=60` unit templates with hardening preserved
> (`opencode.service` stays `Type=simple`). See [the roadmap](docs/roadmap.md) for what comes next.

**GhostLink** puts a local [OpenCode](https://opencode.ai/) coding agent behind a private Telegram bot.
The daemon runs on your laptop, talks to Telegram using **outbound-only long polling**, and exposes no
ports to the internet. The agent keeps working on your files locally; you approve privileged actions
from your phone.

The repository is `ghost-link` and the daemon is `ghost-linkd`. Early planning notes used the working
name `tg-agentd`; they are preserved for provenance under [`docs/`](docs/README.md).

## Why GhostLink

- **Phone as a remote control.** Start tasks, inspect status, approve commands, and cancel runs from
  Telegram while the agent works on your laptop.
- **No inbound surface.** The machine makes outbound requests to Telegram and `127.0.0.1`; there is no
  public webhook, tunnel, or open port in the default design.
- **Consent is explicit.** Editing files and running shell commands require approval in Telegram.
  Destructive or privileged actions are never auto-approved.
- **Safety is enforced below the model.** Prompt injection from a repository or the web is contained by
  OS users, filesystem permissions, and OpenCode permission rules — not by hoping the model behaves.
- **State survives interruptions.** SQLite inbox/outbox queues, idempotent updates, and reconciliation
  after restarts keep the bot consistent after sleep, crashes, or network loss; a systemd watchdog
  restarts hung processes, active runs attempt a best-effort sleep lock, graceful stops are clean,
  and an unexpected shutdown is reported once through the durable outbox.

## How it fits together

```text
Phone (Telegram)
      ▲
      │ outbound only: getUpdates / sendMessage / sendMessageDraft
┌─────┴──────────────────── laptop ─────────────────────┐
│ ghost-linkd                         [service OS user] │
│   transport ──▶ core ──▶ backend                      │
│                  └──▶ SQLite (inbox, runs, outbox)    │
│         │ 127.0.0.1 + HTTP Basic auth                 │
│ opencode serve                      [agent OS user]   │
└─────┬─────────────────────────────────────────────────┘
      │ optional heartbeat (Phase 5)
      ▼
Cloudflare Worker + Cron + D1 ──▶ alert if the laptop goes silent
```

| Component | Responsibility |
| --- | --- |
| **ghost-linkd** | Rust daemon: Telegram transport, domain state machine, adapters, configuration. |
| **Telegram adapter** | Long polling, allowlist filter, commands, inline confirmations, message rendering. |
| **OpenCode adapter** | Typed HTTP client, SSE event subscription, permission and question responses. |
| **Core** | Run state machine and ports; independent of Telegram, OpenCode, and SQLite. |
| **SQLite store** | `chat_state` (session and selected trusted project), `inbox`, `runs`, `pending_actions`, `pending_forms`, `queued_prompts`, `outbox`, `runtime_state`, and schema v10 metadata-only `chat_settings`, `session_aliases`, `bridge_cursors`; nullable attachment metadata columns store only safe media metadata lists (schema v9 v2 JSON with legacy decode), never bytes or base64. Repository and target host schema are v10 after the P1.7 migration. |
| **Optional heartbeat** | Cloudflare Worker, Cron, and D1 for "laptop is offline" alerts without inbound ports. |

More detail: [Architecture](docs/architecture.md) and [Security model](docs/security.md).

## Security invariants

These are non-negotiable product requirements, not nice-to-have features:

1. **Allowlist by numeric `from.id` is mandatory.** Unknown users get silence, discarded before any
   command parsing or logging of message content. Personal chats only.
2. **The agent and the bot daemon run as different OS users.** The agent cannot read the bot token,
   `~/.ssh`, or files outside its allowed projects.
3. **No `--auto` for OpenCode.** Privileged actions stay behind explicit permission rules and
   Telegram confirmation.
4. **One active run per session.**
5. **A prompt is never replayed automatically after a failure.** If delivery is uncertain, GhostLink
   asks the user.
6. **Confirmation buttons are one-time and expire (TTL).** A user cannot confirm what was not shown
   in full.
7. **Ingress rate limits are enforced after allowlist/private admission and before
   inbox/parse/backend/actions.** Optional `[rate_limits]` config, independent Message/Callback/
   Emergency token buckets, one token per album group, bounded in-memory maps, and no content logs.

The full threat model and controls live in [Security model](docs/security.md); reporting a
vulnerability is covered by [SECURITY.md](SECURITY.md).

## Commands

Implemented in Phase 2.1–4.4 (including Phase 3.3 native draft Stop and Phase 4.4 laptop/systemd
operations): `/start`, `/help`, `/mode [pult|bridge]`,
`/projects`, `/project <name>`, `/new`,
`/sessions`, `/resume <alias|session-id>`, `/models`, `/model <provider/model[#variant]>`,
`/variant <name>`, `/status`, `/cancel`
(`/stop` alias), `/alias <name> [session-id]`, `/aliases`, `/unalias <name>`, any text prompt,
one image attachment, a bounded image album, one PDF
document, or one opt-in voice message, busy-session Queue / Interrupt and send
inline buttons, permission confirmations (Once / Always / Deny with Always-rule preview), form
questions (option buttons, free-text answers, multi-field forms, Cancel), trusted
project/session/model/variant context, chat-scoped session aliases with exact trusted-project
validation, alias/short labels and durable outbox switch markers, and stale message confirmation.
Commands accept only trusted `[projects]` names (never raw paths), session list/resume/alias
operations operate only on the current trusted project (aliases are chat-scoped metadata with
safe alias/short labels and static validation/conflict replies), and model listing/selection and
variant selection operate only on enabled chat models for that project; the selected model and
variant live in OpenCode session state (schema v7
added only the outbox, schema v8 added only the numeric `runtime_state` table, schema v9 adds only
nullable attachment metadata columns, and schema v10 adds only metadata-only chat mode, alias, and
cursor tables; no model fields).
Chat modes default to `pult` for every chat/new chat; `/mode bridge` switches the allowlisted
private chat, and commands run in the daemon in both modes (unknown slash commands get static
replies and are never sent as prompts). In bridge mode without a bound session, ordinary
text/media gets a static `/resume`/`/new` instruction with no download, session, or run; with a
bound session it uses the normal daemon pipeline. Every Telegram-originated prompt in both `pult`
and `bridge` modes appends the plain-text final line `└─ Отправлено из Telegram` transiently
exactly once (never stored in SQLite or logged with content) to text, image/album, PDF, voice,
and queued/stale-confirmed dispatch, while final answers/notices use the durable outbox in both
modes. The daemon mirrors the full conversation of any bound trusted session in both `pult` and
`bridge` modes: new user text and bounded inline JPEG/PNG/WebP images (≤4 valid images, ≤10 MiB
each, MIME+magic, HTML-escaped/chunked text ≤4000 UTF-16, escaped italic user signature
`└─ Отправлено с <instance_label>.OpenCode.TUI`, configured `[bridge] instance_label` default
`GhostLink`) and finalized TUI-origin assistant text (text content parts only, streaming partials
wait for `finish`, empty/tool-only steps skipped, escaped/chunked ≤4000 UTF-16 with distinct
assistant signature `└─ Ответ из <instance_label>.OpenCode.TUI` on the last chunk only; no
assistant images) go to Telegram directly best-effort. Telegram-origin user echoes and all
assistant entries after their Telegram user prompt are skipped via nearest-preceding-user origin
dedupe with bounded OpenCode pagination (≤4 message pages + ≤4 older origin-lookup pages per
cycle; cursor pages omit `order` and keep the same optional type, only user nodes retained;
unknown origin fails safe with a static skip), so Telegram final answers arrive once through the
durable outbox without duplicates. User images/captions are bounded (first caption ≤1000 UTF-16),
cursors are session-aware `bridge_cursors` metadata (unchanged schema v10; bootstrap newest
mirrorable user/assistant without history, session switch reset, same-session/restart resume),
and an unavailable/archived/wrong-location session pauses with one static notice and status
`Mirror: paused: session unavailable` until an explicit successful `/resume`, `/new`, or `/mode`
change. `/status` and `/help` show mode, trusted project, bound session (or `none`), and live
mirror state (`disabled` only when unbound, `active` for any bound session in pult or bridge, or
`paused: session unavailable`), never paths, with alias labels alongside safe IDs when
configured. Aliases are
chat-scoped (`/alias <name> [session-id]`, `/aliases` capped at 50 with trusted project key and
short safe IDs, `/unalias <name>`), `/resume <alias|session-id>` resolves current-project aliases
first and rejects other-project aliases without falling back, and successful `/project` changes,
`/resume`, `/new`/automatic pult session creation, and actual `/mode` changes enqueue one durable
outbox plain-text marker `─── переключено на <project> / <label> ───` (alias or short ID or
`none`) after validation and before the reply, while failures/blocked/no-ops/alias CRUD emit none;
markers never enter prompts/OpenCode/captions/queued/pending/inbox or logs. Mirror delivery is
not durable (duplicates/loss possible on crash/ambiguous send); mirror payloads/markers are
never stored in SQLite or logged. P1.1–P1.6 and the P1.7 cutover are deployed on the target host
(2027-01-02, release from main `d1f1e43`/schema v10); P1.5/P1.6 manual smoke completed in the
P1.7 pilot, Issue #136 full-session mirror/marker implementation is repository-side with host
deploy pending an owner local-admin window, cutover/fallback/reboot evidence is in the
[P1.7 report](docs/isolation/2027-01-02-p17-cutover-reboot.md), and P1.8 security gate
(including expanded full-session mirror review) plus
P2.1–P2.3 remain pending.
Active runs also emit throttled ephemeral `sendMessageDraft` previews in private chats with a short
tool status line and native Stop (`can_stop`/`keep_on_stop`): pressing Stop sends
`stopped_message_generation`, which is accepted only from an allowlisted private chat, interrupts
the matching active run once, clears queued prompts, and suppresses further drafts; final answers
are delivered as normal `sendMessage`/document messages through the durable outbox.

A pre-alpha recovery note: admitted messages older than `timeouts.stale_message_secs` (default 300)
are never executed silently. The bot shows the full original message (HTML-escaped, or as a
`stale-message-<short>.txt` document before the buttons when long) with one-time TTL **Send anyway**
/ **Discard** buttons; confirmed commands/plain text (or a confirmed image caption plus attachment
metadata) run once through the normal current-state path, and failed confirmations are discarded.
If polling was unavailable for more than 24 hours, the next
successful poll sends one notice per allowlisted private chat through the durable outbox that
Telegram may have dropped updates; stale messages that still arrive are confirmed normally. The
target host now runs release `ghost-linkd` from main `d1f1e43` with schema v10 after the P1.7
cutover on 2027-01-02 (`ghost-linkd.service` enabled+active sole poller, `opencode.service`
enabled+active on loopback `4096`, owner bridge inactive+disabled; P1.5/P1.6 manual smoke
completed in the P1.7 pilot; P1.8 security gate and P2.1–P2.3 pending; voice disabled/postponed
and not live-verified; see the
[P1.7 host cutover/reboot report](docs/isolation/2027-01-02-p17-cutover-reboot.md), the
[P0.1 media albums/PDF live report](docs/isolation/2027-01-02-media-albums-pdf-live.md), and the
[image attachments live report](docs/isolation/2026-12-31-image-attachments-live.md)); the
earlier 2026-12-31 final production validation with the real OpenCode Go provider passed on
`53d9304`/schema v8 (see the
[final production validation report](docs/isolation/2026-12-31-production-validation.md)), and
interactive live Telegram verification of these paths also completed on 2026-12-31 (see the
[Gate G4 live smoke report](docs/isolation/2026-12-31-gate-g4-smoke.md)).

| Command | Purpose |
| --- | --- |
| `/start`, `/help` | Register an allowed user and show available commands; `/help` also shows current mode, trusted project, bound session (alias plus safe ID when configured, else ID or `none`), and mirror state. |
| `/mode [pult\|bridge]` | Show current chat mode or switch between default `pult` and `bridge` (exact lowercase arguments; invalid/extra arguments get static usage replies). Allowed during an active run; does not switch projects/sessions or replay history; explicit actual mode change emits one durable outbox switch marker (same-mode reply emits none but still rechecks the mirror). |
| `/projects` | List trusted project names in sorted order and mark the current selection. |
| `/project <name>` | Select a trusted project by config key; clears the current session mapping, is blocked during an active run, and emits one switch marker (`none` label) only when the project actually changes. |
| `/new` | Start a fresh OpenCode session in the current trusted project; emits one switch marker (short ID label) before the reply. Automatic pult session creation emits the same single marker before the prompt. |
| `/alias <name>` | Assign a validated alias (`[a-z0-9][a-z0-9_-]{0,31}`) to the currently bound session after exact trusted-project validation; without a bound session replies with static guidance; allowed during an active run; no switch marker. |
| `/alias <name> <session-id>` | Validate and alias a session in the current trusted project even when unbound (404/error/archived/wrong-project/duplicates/collisions get static replies with no save or binding change); no switch marker. |
| `/aliases` | List this chat's aliases across currently trusted projects as trusted project key, alias, and short safe session ID (first 8 chars), capped at 50 with an omitted note; empty/store-error replies static; no paths/titles/content. |
| `/unalias <name>` | Delete one chat-scoped alias and reply statically removed/not-found without changing binding or emitting a marker. |
| `/sessions` | List recent root sessions for the current trusted project (sanitized titles, current marker, `- <alias> (<short-id>) — <title>` when a chat/project alias exists else full safe ID). |
| `/resume <alias\|session-id>` | Resolve a current chat/project alias first, reject aliases belonging only to another project without falling back, otherwise resume as a session ID verified to belong to the current trusted project; preserves active-run/target blocks and rejects archived targets; on success emits one durable switch marker before the reply, failures emit none. |
| `/models` | List enabled chat models for the current trusted project (sorted, capped at 30 with a count/hint, current marker when available). |
| `/model <provider/model[#variant]>` | Set the model and optional advertised variant for the verified current session from the current project's enabled catalog (`#default` resets the variant); blocked during an active run; unknown/disabled models and unavailable variants are refused. |
| `/variant <name>` | Switch the verified current session model to an advertised catalog variant without changing the model, or reset it with `default`; blocked during an active run; unknown/unavailable variants are refused with a bounded list of available variants. |
| `/status` | Show backend health, current mode (`pult`/`bridge`), current trusted project name, current bound session (`<alias> (<id>)` when a chat/project alias exists, else ID or `none`), session model (`provider/model[#variant]`, `none`, or `unavailable`), active run, pending confirmation/form counts, and live mirror state (`disabled` only when unbound, `active` for any bound session in pult or bridge, or `paused: session unavailable`). |
| `/cancel` (`/stop`) | Interrupt the active run and clear queued prompts for the session. |
| Any text | Send a prompt to the agent (busy sessions offer Queue or Interrupt and send) or answer a free-text form question while one awaits text. Stale messages (older than `timeouts.stale_message_secs`) require Send anyway / Discard first. |
| Any image, album, PDF, or voice | Send one photo or JPEG/PNG/WebP image document (up to 10 MiB) with an optional caption (default `Please analyze the attached image.` if omitted), a Telegram media-group album of up to 10 such images (10 MiB each, 30 MiB total; captions combined in order or default `Please analyze the attached images.`), one non-album `application/pdf` document (up to 10 MiB; caption or default `Please analyze the attached PDF document.` plus transient locally extracted text in a fixed delimiter section; no raw PDF `files`), or one non-album Telegram `voice` message (Ogg/Opus up to 10 MiB and 1–300 s; requires explicit `[voice] transcription_model`; transcript becomes transient plain prompt text with no `files`). Media messages bypass form text routing; busy sessions offer Queue or Interrupt and send with attachment metadata preserved; stale media require Send anyway / Discard first. Voice without opt-in gets `Voice messages are not enabled.`; unavailable/non-audio transcription models get `Voice transcription is not available right now.`; `audio` music files, voice/PDF in albums, albums over 10 items, oversized/invalid media, and failed downloads/magic/extraction/transcription get a polite static refusal with no automatic retry. |
| Inline buttons | Queue / Interrupt and send for busy sessions; permission Once / Always / Deny with Always-rule preview; form option buttons and Cancel; Send anyway / Discard for stale messages; Telegram's native draft Stop button for active streaming drafts (same interrupt/queue-clear semantics, only from the allowlisted private chat). |

### Telegram command menu

The Telegram command menu is scoped to positive allowlisted owner private chats only (derived from
`telegram.allowed_user_ids`; never global and never for strangers) and advertises only validated,
actually implemented commands from `BotCommand::default_commands()` including `/mode` since
Issue #121 (Telegram limits enforced: 1–32 lowercase command characters, 1–256-character
non-control descriptions, at most 100 entries); both modes use the same working command list.
At startup after `deleteWebhook`, `ghost-linkd` syncs the scoped menu via `setMyCommands` with
`{commands, scope:{type:"chat", chat_id}}` under a bounded 5 s total budget; failures/timeouts log
only static operation/counts/error kind/numeric API status (never chat IDs, tokens, command
content, or descriptions) and never block `READY=1`. On graceful SIGTERM/SIGINT shutdown, after
background tasks and the outbox worker stop, the daemon clears the same scoped menu via
`deleteMyCommands` under a bounded 5 s total budget before writing `clean_shutdown=1` and exiting
0; failures/timeouts never fail shutdown. A crash/SIGKILL can leave the scoped menu visible until
the next daemon start or the guarded P1.7 fallback clear; normal operation never advertises
non-working commands. Issues #119 and #121 (menu lifecycle and `/mode` bridge routing) are
implemented in repository code/tests and deployed on the target host in the P1.7 release
(`d1f1e43`/schema v10).
See [Architecture](docs/architecture.md#516-scoped-command-menu-lifecycle-issue-119),
[Configuration](docs/configuration.md#command-menu-lifecycle-no-config-fields),
[Security](docs/security.md), and
[Runbook](docs/runbook.md#telegram-command-menu-missing-stale-or-not-clearing-at-stop).

## Ingress rate limits

Ingress rate limits (Issue #117, ADR-0007 / invariant I15; deployed on the target host in the
P1.7 release `d1f1e43`/schema v10) apply to allowlisted private chats strictly after admission and duplicate
`update_id` checks and before inbox insertion, parsing, backend calls, or Telegram actions. Optional
`[rate_limits]` configuration defaults to enabled with per-chat Message capacity 20 / refill
30/min, Callback 12 / 12/min, and independent Emergency 5 / 5/min for `/cancel` and `/stop`
(including optional valid `@bot` suffix); capacities are bounded 1–1000 and refills 1–10,000/min,
changes require a config file edit plus service restart, and `enabled = false` bypasses limits for
rollback. Album items reserve one Message token per `(chat_id, media_group_id)` on the first item,
covered members consume no extra tokens, and a denied group drops all items without partial inbox
rows. At most one static content-free warning per chat per 60 s is sent best-effort for over-limit
message/emergency drops (callback drops are silent); buckets, reservations, and warning windows are
bounded in memory with GC/eviction and reset on restart, and no SQLite schema change is involved.
Logs contain no message text, captions, command arguments, callback data, file IDs, or tokens. See
[Configuration](docs/configuration.md#rate_limits), [Architecture](docs/architecture.md#515-ingress-rate-limits-issue-117),
and [Runbook](docs/runbook.md#ingress-rate-limits-drops-static-warning-triage-and-tuning).

## Image attachments, albums, PDF documents, and voice messages

Incoming image attachments, albums, single PDF documents, and opt-in voice messages are supported
for allowlisted owners in private chats only.
A message may carry one photo or one image document with MIME `image/jpeg`, `image/png`, or
`image/webp` and an optional caption. Telegram media-group albums (`media_group_id`, 1–10 such
image items, up to 10 MiB each and 30 MiB decoded total) are collected in memory across adjacent
polls with a 750 ms idle debounce and a 3 s maximum wait, flush at 10 items or before a same-chat
non-album message, and are ordered deterministically by `message_id` ascending; while albums are
pending the poll timeout is shortened to 1 s. Every item is inserted into the inbox before its
offset is acknowledged, duplicate `update_id` values are ignored, and collection state is
memory-only so a crash/restart never auto-dispatches or replays uncertain album rows.

The adapter parses only bounded metadata (`file_id`, MIME, optional size, sanitized filename,
bounded `media_group_id`) and never downloads before ingress admission. Any unsupported or
malformed item in an album (non-image document, voice/PDF, `audio` music files, video, sticker,
mixed media, bad group id/metadata) or an album over 10 items refuses the whole album atomically with a polite
static message and no partial prompt. For fresh idle prompts the daemon validates metadata and
prepares/downloads all items before creating a session/run or calling OpenCode: `getFile` plus the
Bot API file endpoint with validated relative paths, per-image 10 MiB and total 30 MiB decoded
caps, zero-byte rejection, magic validation (JPEG/PNG/WebP) against each declared MIME, and one
transient OpenCode prompt `files` array (up to `MAX_PROMPT_FILES = 10`). Single images keep
`name: image.<ext>`; albums use ordered `image-1.<ext>`, `image-2.<ext>`, ... . The prompt text is
the caption(s): single caption or `Please analyze the attached image.`; album non-empty captions
joined in order by a blank line or `Please analyze the attached images.`. Captions never execute
slash commands and media messages bypass free-text form routing. Non-image/non-PDF/non-voice
documents, stickers, video, `audio` music files, animations, combined media keys, malformed
metadata, oversized reports/downloads, download failures, and unknown or mismatched magic are
refused politely without an OpenCode call/run or automatic retry.

Raw bytes, base64 payloads, file IDs, filenames, and captions are never logged. The metadata
model introduced in SQLite schema v9 remains compatible in schema v10 (media columns needed no
migration): nullable `attachment_json` columns on `inbox`, `pending_actions`,
and `queued_prompts` store safe metadata JSON as a v2 list (`version:2`, `attachments` array)
and decode legacy v9 single-image objects as one-item lists; corrupt/invalid/base64/data-URL or
over-limit metadata is rejected. Captions remain only in existing prompt text fields; `Debug`
output redacts metadata and OpenCode request files. Stale media require the normal Send anyway /
Discard confirmation showing the full caption (or `(image attachment)` / `(image album, N images)`)
plus per-item MIME/size metadata, with the full content as a document before buttons when long,
and re-download only at confirmed dispatch; busy Queue / Interrupt pending actions and queued
prompts preserve metadata and download at dispatch time, with safe failure notices and no
automatic prompt replay. Issues #93 albums and #94 PDF support are deployed and live-verified on
the target host release `f5d64a4`/schema v9 (P0.1, 2027-01-02; see the
[P0.1 media albums/PDF live report](docs/isolation/2027-01-02-media-albums-pdf-live.md));
Issue #95 opt-in voice is deployed in that release but remains disabled by default/postponed and
not live-verified (config reverted to pre-media without `[voice]`). Later on 2027-01-02 P1.7
deployed the repository P1.1–P1.6 work on schema v10 (main `d1f1e43`); see the
[P1.7 host cutover/reboot report](docs/isolation/2027-01-02-p17-cutover-reboot.md).

Single PDF documents (Issue #94; deployed and live-verified on the target host release
`f5d64a4`/schema v9 on 2027-01-02, see the
[P0.1 media albums/PDF live report](docs/isolation/2027-01-02-media-albums-pdf-live.md)) follow
the same admission/metadata-only persistence rules. Only non-album
`message.document` messages with exact trimmed/case-normalized MIME `application/pdf` are
accepted; PDF inside a media group is refused atomically with the album. Metadata is bounded
(`file_id`, optional sanitized filename, optional `file_size` up to 1 GiB with >10 MiB retained
for pre-download refusal). At fresh/confirmed/queued dispatch the daemon downloads with the same
validated relative path/disabled redirects/30 s timeout/zero-byte rejection/10 MiB streaming cap,
requires the `%PDF-` magic prefix, writes bytes to a unique service-private `0600` temp file
removed on every path, and extracts locally with fixed `pdftotext` argv
(`-q -enc UTF-8 -f 1 -l 101 <temp> -` bounded page probe, no shell, cleared env plus minimal
`PATH`, null stdin/stderr, 10 s timeout kill+reap), splitting form-feed page separators to keep
only the first 100 pages and mark an extra 101st page as truncated, a 1 MiB stdout cap, and a
100,000-character UTF-8-boundary cap with a fixed truncation marker appended once. Controls except newline/tab are stripped; empty/whitespace,
timeout, non-zero, unreadable/encrypted, I/O, or missing-binary results give a static refusal with
no OpenCode call/run/retry. The prompt text is the caption (or `Please analyze the attached PDF
document.`) plus fixed `----- BEGIN EXTRACTED PDF TEXT -----` / `----- END EXTRACTED PDF TEXT -----`
delimiters around the transient extracted text; no `files` are sent and extracted text is never
stored in SQLite/logs/`Debug`. Stale PDF confirmations show the full caption (or `(PDF document)`)
and `PDF: application/pdf (<size> bytes)` metadata without file_id/filename, with long content as a
document before buttons; Discard/expiry never download, Send anyway extracts once. Busy
Queue/Interrupt and queued prompts keep only safe metadata and caption and extract once at
dispatch, with static failure notices and no retry. Schema v9 `attachment_json` v2 lists carry
kind `pdf` metadata alongside images (legacy single-image decoding preserved). `poppler-utils`
(`pdftotext`) must be installed and verified under service hardening on the deployment host (`sudo
-u ghostlink pdftotext -v`); on the target host `pdftotext` 26.12.0 was verified executable and
working as `ghostlink` under service hardening on 2027-01-02 (P0.1). GhostLink never installs
packages automatically and a missing binary yields the static extraction refusal. Static PDF
refusals cover too large (10 MiB), download
failure, invalid/mismatched magic, and extraction failure/empty text without filenames or raw
errors.

Single voice messages (Issue #95; present in the deployed releases but
disabled by default and not live-verified; owner postponed voice on 2027-01-02 and config was
reverted to pre-media without `[voice]`) are accepted only from Telegram `message.voice` (Ogg/Opus
up to 10 MiB and 1–300 s); `audio` music files and voice in albums remain unsupported.
Transcription
requires explicit opt-in `[voice] transcription_model = "<provider>/<model>"` (strict plain
`provider/model` syntax, no variant/whitespace/path/URL); absent or empty disables voice and
returns `Voice messages are not enabled.` with no download/catalog/transcription/prompt/run.
When enabled, fresh/confirmed/queued dispatch validates the configured exact enabled model in the
location-scoped project catalog (`type` `chat` or `transcription` with `capabilities.input`
containing `audio`) before downloading; missing/disabled/non-audio/catalog-error models return
`Voice transcription is not available right now.` with no backend work. Downloads use the same
validated relative-path/disabled-redirects/30 s/zero-byte/10 MiB streaming path and must match
`OggS` plus `OpusHead` within the first 64 bytes; failures get static refusals with no
transcription/prompt/run/retry. Transcription is one no-retry, 60 s-bounded
`POST /api/experimental/generate/transcription` call with `{model:{providerID,id},audio:{data:
<base64>,mime:"audio/ogg",name:"voice.ogg"}}`; the adapter validates model ref and Ogg/Opus bytes
locally, redacts `Debug`/errors (including API/base64/data-URI/filename/model values), and logs no
request body or transcript. The `{data:{text,...}}` response tolerates extra fields, trims text,
and rejects empty/whitespace/over-20,000-character/malformed results as
`Could not transcribe the voice message. It was not sent to OpenCode.` A valid transcript becomes
transient prompt text as-is with no `files`, is never stored in SQLite/logs/`Debug`, and never
executes slash commands/forms even if it starts with `/`. Stale voice confirmations show
`(voice message)` (or caption) plus `audio/ogg`, duration, and size metadata without
`file_id`/filename, with document-before-buttons for long content; Discard/expiry never
download/transcribe, Send anyway transcribes once. Busy Queue/Interrupt pending actions and
queued prompts store only Voice metadata (no transcript) and transcribe once at dispatch; failures
mark the run failed with a static notice and never requeue/retry. No local STT/Whisper engine is
added. Production voice remains disabled/postponed and not live-verified until the owner
explicitly opts in with an audio-capable model and passes a separate live-verification gate in
the [Runbook](docs/runbook.md#incoming-voice-messages-opt-in-enablement-refusals-and-live-verification-gate);
the failed temporary P0.1 probe and reverted pre-media config are recorded in the
[P0.1 media albums/PDF live report](docs/isolation/2027-01-02-media-albums-pdf-live.md).

On 2026-12-31 the daemon was deployed to the target host from main `4b5f4a1` (schema v9,
v8→v9 migration preserving rows) and the real-provider photo live test passed end-to-end through
the durable outbox, including a real `shell` permission card approved Once. The owner's local
TUI bridge (outside this repository) was also updated and live-verified for images in both
directions: Telegram photos/image documents up to 10 MiB forward to the TUI/OpenCode, and up to
4 TUI images per message forward to Telegram via `sendPhoto` with escaped caption and italic
signature; no echo or content logging. At that deployment the bot supported one image per
Telegram message (10 MiB maximum, JPEG/PNG/WebP only). On 2027-01-02 P0.1 deployed the media
release from main `f5d64a4` (schema v9 unchanged): multi-image albums and single PDF documents
were live-verified with synthetic inputs and the durable outbox, `pdftotext` 26.12.0 was verified
under `ghostlink` service hardening, and voice remained disabled/postponed/not live-verified
after the temporary probe failed and config was reverted to pre-media without `[voice]`; see the
[P0.1 media albums/PDF live report](docs/isolation/2027-01-02-media-albums-pdf-live.md).
On 2027-01-02 P1.7 then deployed main `d1f1e43`/schema v10, including the P1.1–P1.6 features,
and cut over to `ghost-linkd` as sole poller; see the
[P1.7 host cutover/reboot report](docs/isolation/2027-01-02-p17-cutover-reboot.md). `audio`
music/other document support, PDF/voice-in-albums, raw PDF pass-through, local STT, and outbound
bot media remain unsupported (bounded reverse-mirror images excepted), voice stays disabled by
default until explicit opt-in and a separate live gate, and GhostLink bot reports remain
text/emoji only. See
the [image attachments live report](docs/isolation/2026-12-31-image-attachments-live.md).

## Read-only health check

[`scripts/health-check.py`](scripts/health-check.py) is a Python 3 stdlib-only read-only helper for
the hybrid and post-cutover laptop deployment. `--mode hybrid` (default; pre-cutover/rollback) checks
`opencode.service` (active+enabled), `ghost-linkd.service` (disabled/manual), the owner's local
Telegram TUI bridge, and single-poller hybrid state. `--mode cutover` (current host,
post-cutover/reboot smoke) requires `opencode.service` and `ghost-linkd.service` active+enabled,
the user bridge inactive+disabled, and `ghost-linkd.service` as sole poller (unavailable user bus
SKIPs safely; conflicts fail; fallback/no-poller warn). Both modes check the unauthenticated
loopback `/api/info` endpoint (expects HTTP 401 JSON object) and optional `--db` read-only checks
opened with `mode=ro` for schema 10 by default (`--expected-schema 9` remains supported for
rollback/transition): presence of the v10 `chat_settings`/`session_aliases`/`bridge_cursors`
tables when expected schema is at least 10, `PRAGMA quick_check`, `clean_shutdown` consistency,
aggregate run/outbox counts, and attachment metadata base64/data URL patterns. Output is
static/aggregate only (`--json` supported), exit codes are `0`/`1`/`2` (invalid `--mode` exits
2), and the tool never mutates host state or prints secrets, IDs, rows, paths, or raw errors.
Both `--mode cutover` health checks passed on the target host after the P1.7 reboot (2027-01-02);
see the [P1.7 host cutover/reboot report](docs/isolation/2027-01-02-p17-cutover-reboot.md), the
[operator runbook](docs/runbook.md#read-only-hybrid-health-check), and the
[2026-12-31 host verification report](docs/isolation/2026-12-31-hybrid-health-check.md).

## Roadmap

| Phase | Outcome | Status |
| --- | --- | --- |
| **Bootstrap** | Repository, governance, CI baseline, security hygiene, agent workspace. | Done |
| **0. Research & decisions** | Decisions D1–D4 accepted (ADR-0002–0005); OpenCode 2.7.0 API spike and sanitized fixtures. | Done — D1–D4 accepted; OpenCode 2.7.0 API spike and fixtures published (Gate G0 closed) |
| **1. Foundation & isolation** | Cargo workspace, config validation, OS sandbox, rollback, secrets. | Done — Gate G1 closed; Phase 1.3 live bot run passed (test token + mock OpenCode provider); production provider configured 2026-12-31 (OpenCode Go, mock removed, 10-rule baseline unchanged); final real-provider validation passed 2026-12-31 |
| **2. MVP dialogue** | Polling loop, inbox, `/new`, prompt, OpenCode adapter, reliable output. | Done — Phase 2.1–2.4 complete (dialogue, busy controls, formatted output/documents; mock-tested) |
| **3. Agent control** | Confirmations, forms, cancel, projects, sessions, models. | Implementation done (mock-tested) — Phase 3.1 permissions, Phase 3.2 forms/questions, Phase 3.3 `/cancel` + native draft Stop, and Phase 3.4 trusted project/session/model context plus `/variant` done; target-host redeploy done, interactive live smoke and real-provider validation completed 2026-12-31 |
| **4. Reliability** | Streaming draft, outbox, restart recovery, systemd integration. | Implementation complete and deployed — Phase 3.3 native draft Stop, Phase 4.1 streaming drafts, Phase 4.2 durable outbox, Phase 4.3a stale-message confirmation + >24h offline gap reporting, Phase 4.3.1 confirmation reconciliation, and Phase 4.4 laptop/systemd operations (watchdog/notify, graceful shutdown, sleep inhibition, crash notices); live redeploy and non-interactive Gate G4 technical smoke passed 2026-12-30; Gate G4 live verification completed 2026-12-31 (interactive smoke, sleep/wake, accepted honest inhibit denial); production configuration applied 2026-12-31 (OpenCode Go provider, 8 trusted projects with ACLs); final production validation completed 2026-12-31 on deployed `53d9304` (`ProtectHome=read-only` unit sync); Issue #80 added `SuccessExitStatus=143` to the opencode template; host apply verified 2026-12-31 (Issue #82), accepted honest inhibit denial; Issue #33 image attachments completed and live-verified 2026-12-31 on deployed `4b5f4a1`/schema v9; P0.1 media deploy/live verification completed 2027-01-02 on deployed `f5d64a4`/schema v9 ([P0.1 report](isolation/2027-01-02-media-albums-pdf-live.md)); ADR-0007 P1.1–P1.6 (schema v10, rate limits/I15, menu lifecycle, pult/bridge modes, bounded reverse mirror, session aliases/switch markers) deployed 2027-01-02 in P1.7 from main `d1f1e43` with schema v9→v10 migration, P1.5/P1.6 pilot smoke, cutover (`ghost-linkd.service` enabled+active sole poller, owner bridge inactive+disabled, legacy port `49374` retired, owner TUI routed to `4096`), fallback safeguards/smoke, and reboot health checks PASS ([P1.7 report](isolation/2027-01-02-p17-cutover-reboot.md)); voice disabled/postponed/not live-verified; P1.8 security gate and P2.1–P2.3 pending; no full production-readiness claim |
| **5. Heartbeat (optional)** | External offline alert via Cloudflare Worker, Cron, D1. | Optional — not implemented; any future work requires a scoped Issue/ADR |
| **6. Verification & release** | Tests, attack scenarios, security checklist, runbook, release. | Planned |

The MVP is Phases 0–3: without confirmations the bot is either useless or dangerous. Details and exit
criteria are in [Roadmap](docs/roadmap.md).

## Repository map

```text
.agents/            Agent skills and usage notes (Russian, working language)
.github/            CI, rulesets, templates, CODEOWNERS, Dependabot, release notes config
assets/             Logo and visual assets
config/             Example TOML configuration (non-secret settings)
crates/             Rust workspace crates (core, tg, opencode, store, ghost-linkd)
deploy/             OpenCode permission baseline and systemd unit templates
docs/               Architecture, roadmap, security, isolation, secrets, ADRs, source notes
docs/isolation/     Isolation verification reports (bubblewrap dev sandbox, target host)
scripts/            Local checks and read-only ops tooling (health-check.py, isolation-check.sh)
.githooks/          Pre-commit secret and file guard
AGENTS.md           Orchestrator rules (Russian)
STATE.md / NEXT.md  Current working state and next 1-3 steps (Russian)
CHANGELOG.md        Notable changes (English, Keep a Changelog)
Cargo.toml          Cargo workspace manifest; Cargo.lock pins the dependency graph
rust-toolchain.toml Stable Rust channel with rustfmt and clippy
deny.toml           cargo-deny policy for advisories, bans, licenses, and sources
```

## Documentation

| Document | What it covers |
| --- | --- |
| [Architecture](docs/architecture.md) | Target components, data flows, state, storage, and accepted decisions. |
| [Roadmap](docs/roadmap.md) | Phases, gates, and definition of done. |
| [Security model](docs/security.md) | Assets, trust boundaries, threats, and invariants. |
| [Configuration](docs/configuration.md) | TOML schema, validation rules, CLI usage, logging policy, secret separation. |
| [Isolation](docs/isolation.md) | OS users, filesystem layout, systemd units, ACLs, target-host verification, Gate G1. |
| [Operator runbook](docs/runbook.md) | "Bot is silent" triage, read-only hybrid/cutover health checks, P1.7 cutover/fallback/rollback operations, credential/config hygiene, and safety rules. |
| [Target-host Gate G1 verification](docs/isolation/2026-12-29-target-host-verification.md) | Phase 1.2 target-host OS-user/ACL/systemd isolation evidence, Gate G1 closure, and Phase 1.3 live Telegram run. |
| [Live Phase 3.4 redeploy](docs/isolation/2026-12-29-live-redeploy-3.4.md) | Phase 3.4 target-host binary/unit update, schema v3→v6 migration, startup smoke, model catalog warm-up, and remaining production items. |
| [Live Phase 4 redeploy and Gate G4 technical smoke](docs/isolation/2026-12-30-live-redeploy-4.md) | Phase 4 target-host binary/unit update, schema v6→v8 migration, notify/watchdog/crash/restart/graceful-stop technical smoke, and remaining production items. |
| [Gate G4 live smoke](docs/isolation/2026-12-31-gate-g4-smoke.md) | Interactive owner-driven Telegram smoke, sleep/wake recovery, honest `systemd-inhibit` denial, cleanup, and follow-up status. |
| [Production configuration applied](docs/isolation/2026-12-31-production-configuration.md) | OpenCode Go provider/model, OAuth credential import, token decision, hybrid systemd enablement, trusted project ACLs, and follow-up status. |
| [Final production validation](docs/isolation/2026-12-31-production-validation.md) | Deployed `53d9304` binary, `ProtectHome=read-only` unit fix, real-provider `/variant`, prompt, and permission validation, cleanup, and follow-up status (earlier state; later updated to `4b5f4a1`/schema v9). |
| [Image attachments deploy and live verification](docs/isolation/2026-12-31-image-attachments-live.md) | Deployed `4b5f4a1` binary/schema v9, v8→v9 migration, local TUI bridge images both directions, real-provider bot photo + permission Once, metadata-only DB/logs, cleanup, final state, and limits. |
| [P1.7 host cutover, fallback, and reboot](docs/isolation/2027-01-02-p17-cutover-reboot.md) | Deployed `d1f1e43`/schema v10, pilot smoke, cutover final state (sole `ghost-linkd`, bridge disabled, legacy `49374` retired, owner TUI→`4096`), fallback safeguards/smoke, reboot health checks, rollback readiness; P1.8/P2 pending. |
| [Media albums and PDF deploy and live verification](docs/isolation/2027-01-02-media-albums-pdf-live.md) | Earlier P0.1 deploy of `f5d64a4` media release/schema v9: albums/PDF live-verified, `pdftotext` verified, voice postponed/disabled after failed probe and config revert, cleanup/final state. |
| [Hybrid read-only health check](docs/isolation/2026-12-31-hybrid-health-check.md) | Owner read-only checks of hybrid services, bridge, and OpenCode 401 JSON health plus privileged `mode=ro` SQLite checks (schema 9, `quick_check`, aggregates/metadata); no host mutation. |
| [Secrets](docs/secrets.md) | How credentials are stored, delivered, rotated, and redacted. |
| [Repository settings](docs/repository-settings.md) | Rulesets, required checks, merge policy, labels, security features. |
| [ADRs](docs/adr/README.md) | Accepted decisions and the template for new records. |
| [Contributing](CONTRIBUTING.md) | Issues, branches, Conventional Commits, PR flow, local checks. |
| [Agent workspace](.agents/README.md) | Skills available to the orchestrator and how they are used. |
| [Changelog](CHANGELOG.md) | What has changed, by release. |

## Contributing

Contributions are welcome. Work happens in short-lived branches created from `main`; `main` is
protected and accepts changes only through pull requests with green CI and squash merges. Read
[CONTRIBUTING.md](CONTRIBUTING.md) before opening a PR.

- Report bugs and propose features through the issue templates.
- Report vulnerabilities privately via [SECURITY.md](SECURITY.md).
- Never commit real tokens, passwords, user IDs, message contents, or database files.

## License

[MIT](LICENSE) © 2026 GhostLink contributors.
