# Image attachments deploy and live verification (2026-12-31)

- **Date:** 2026-12-31
- **Status:** Issue #33 incoming image attachments completed and live-verified on the target host:
  daemon support merged in main `4b5f4a1` (PR #84), release `ghost-linkd` built from `4b5f4a1`
  deployed with SQLite schema v9 (v8→v9 migration preserving rows), the owner's local Telegram TUI
  bridge updated outside this repository for images in both directions, and the GhostLink bot
  verified live with a real photo, the real OpenCode Go provider, and a real permission Once
  flow. This is a bounded synthetic live verification, not a full production-readiness claim;
  limits and remaining optional follow-ups are listed below.
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); OpenCode 2.7.0 on loopback `127.0.0.1:4096` with the built-in OpenCode
  Go provider model `opencode-go/deepseek-v4.1-flash`, 8 trusted projects, and the unchanged
  10-rule permission baseline; `ghost-linkd.service` (`Type=notify`, `WatchdogSec=60`,
  `ProtectHome=read-only`) and `opencode.service` (`SuccessExitStatus=143`); owner's local
  Telegram TUI bridge outside this repository, active and owning the bot by default outside the
  test window; the pre-existing unrelated OpenCode instance on loopback port `49374` was left
  untouched.
- **Deployed artifact:** release `ghost-linkd` built from main `4b5f4a1` (Issue #33 daemon image
  support, PR #84) and installed at `/usr/local/bin/ghost-linkd`; SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`. Root-only backups:
  previous binary `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and pre-migration database
  `/var/backups/ghostlink-4/ghost-link.db.pre-v9`. `ghost-linkd --config
  /etc/ghostlink/ghost-link.toml --check-config` passed as `ghostlink`; the installed
  `ghost-linkd.service` retained `ProtectHome=read-only` and the previous hardening/unit state.
- **Scope:** deploy the `4b5f4a1` daemon release and migrate the host database from schema v8 to
  v9; update the owner's local TUI bridge for inbound and outbound images; live-verify an image
  through the local bridge and a photo prompt through the GhostLink bot with the real OpenCode Go
  provider; verify metadata-only persistence and redacted logs; clean up and restore the hybrid
  service/bridge state. No Rust code, systemd templates, scripts in this repository, credentials,
  or host configuration beyond the deployed binary/database migration were changed by this step.
- **Credentials/privacy:** no token, OAuth value, password, Basic auth header, allowlist/user ID,
  owner chat ID, username, hostname, personal path, private project name/path, or private message
  or image content is recorded. Only the synthetic caption `Опиши изображение одним предложением`
  is referenced; it is a test input, not a real conversation. Raw logs, image payloads, and
  root-only backups remain outside the repository.

## Deployed artifact and schema v9 migration

- Release `ghost-linkd` built from main `4b5f4a1`; SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`.
- Root-only backups: previous binary
  `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and database
  `/var/backups/ghostlink-4/ghost-link.db.pre-v9`.
- `--check-config` passed as `ghostlink`; the installed unit kept `ProtectHome=read-only` and the
  existing hardening lines unchanged.
- SQLite migrated in place v8→v9, preserving rows. Pre-migration counts:

| Table | Pre-migration rows |
| --- | --- |
| `inbox` | 62 |
| `chat_state` | 1 |
| `runs` | 22 |
| `pending_actions` | 10 |
| `pending_forms` | 3 |
| `queued_prompts` | 0 |
| `outbox` | 50 |
| `runtime_state` | 3 |

- Pre-migration checks: active runs 0, `PRAGMA quick_check=ok`.
- Post-start checks: schema v9, nullable `attachment_json` columns present on `inbox`,
  `pending_actions`, and `queued_prompts`, rows preserved, active runs 0, `PRAGMA quick_check=ok`.
- Startup logs were clean and showed daemon ready, outbox worker started, and the OpenCode event
  stream connected.

## Owner's local Telegram TUI bridge (outside this repository)

The owner's local Telegram TUI bridge is an operational script outside this repository. It was
backed up before each change (`.bak-2026-12-31-images`,
`.bak-2026-12-31-reverse-images`), updated, and live-verified in both directions. The bridge
service remained active with `NRestarts=0`; state file permissions were preserved; logs contain
no image content or secrets.

### Telegram → TUI

- Accepts photos (largest size) and image documents with MIME `image/jpeg`, `image/png`, or
  `image/webp` up to 10 MiB, with caption or a safe fallback prompt, magic/MIME and size
  validation, and an OpenCode prompt `files` data URL with a bottom marker.
- Live test: a Telegram image reached the local TUI/OpenCode and the model saw the image. Logs
  showed `image forwarded` and `tui_skipped_origin` (no echo back to Telegram).
- Bridge tests: 16 loopback tests passed.

### TUI → Telegram

- Forwards images with `sendPhoto` multipart upload, an HTML-escaped caption plus an italic
  signature line, limits of up to 4 images and 10 MiB per image, and canonical image names.
- Live test: a TUI image was forwarded to Telegram with its caption/signature and no echo;
  bridge tests: 15 reverse loopback tests passed (31 bridge loopback tests total).
- Logs contained no content or secrets; the daemon bot path remains single-image per message
  even though the local bridge can forward up to 4 images per message.

## GhostLink bot live verification (real OpenCode Go provider)

The owner's local bridge was stopped for exclusive bot polling during the manual window.

- The owner sent a photo to the GhostLink bot with the synthetic caption
  `Опиши изображение одним предложением`.
- Sanitized daemon logs recorded the image download/validation and prompt path:
  `image attachment downloaded and validated mime="image/jpeg" bytes=5418`, then
  `image prompt accepted by OpenCode run_id=23`.
- The real OpenCode Go model produced a final description of the image, delivered through the
  durable outbox:
  `outbox item delivered outbox_id=51 kind="html" purpose="final_answer" attempts=1`.
- A real-model `shell` permission request was gated with the normal Once / Always / Deny card
  and approved Once:
  `decision="once" context="permission once callback"`; the Once/TTL flow and no-`--auto`
  baseline were preserved.
- Log leak scan: 0 raw base64/data URL occurrences in the journal. Database checks found safe
  attachment metadata only: inbox metadata rows 1, pending/queued metadata rows 0, and
  base64/data-URL pattern counts `[0, 0, 0]` across the scanned attachment/DB fields.

## Security, cleanup, and final state

| Check | Observed | Status |
| --- | --- | --- |
| Schema and data | Schema v9 with `attachment_json` columns on `inbox`/`pending_actions`/`queued_prompts`; v8 rows preserved; active runs 0; `PRAGMA quick_check=ok` | PASS |
| Metadata-only persistence | Inbox attachment metadata rows 1; pending/queued metadata rows 0; no raw base64/data URL in `attachment_json` or journal (`[0, 0, 0]` scan counts) | PASS |
| Local bridge both directions | Telegram→TUI live image reached TUI/OpenCode with model visibility and no echo; TUI→Telegram live image forwarded with caption/signature and no echo; 16 + 15 = 31 loopback bridge tests | PASS |
| Bot photo prompt | Real JPEG photo downloaded/validated (`bytes=5418`), accepted by OpenCode (`run_id=23`), real OpenCode Go answer delivered through outbox (`outbox_id=51`, `attempts=1`) | PASS |
| Permission flow | Real-model `shell` request gated Once/Always/Deny; Once approved (`decision="once" context="permission once callback"`) | PASS |
| Graceful stop / cleanup | Graceful stop recorded `clean_shutdown=1`, active runs 0, outbox 51 rows all `done`; schema v9 | PASS |
| Final service state | `opencode.service` enabled and active (unauthenticated `/api/info` HTTP 401); `ghost-linkd.service` disabled and inactive (hybrid manual); owner's local TUI bridge active | PASS |
| Host state | No host config or hardening changes beyond the previously applied unit/state; `/etc` unchanged | PASS |

## Limits and follow-ups

- **Limits:** one image per Telegram message; albums/media groups are not grouped and each
  message is processed separately; maximum 10 MiB; only JPEG/PNG/WebP images are accepted; no
  voice, PDF, or other document attachments; outbound bot reports remain text/emoji (no bot
  image attachments); the local bridge can forward up to 4 images per message but the bot daemon
  path stays single-attachment. The live verification used synthetic input and a bounded window
  and does not overclaim full production readiness.
- **Remaining work:** maintain the hybrid state and heartbeat-style health/post-change
  verification; optional Phase 5 Cloudflare heartbeat remains optional and not implemented; an
  optional future narrow polkit exception for `systemd-inhibit` remains optional and would need
  security review and live verification; Issue #33 is closed, and any follow-ups/backlog remain
  scoped without adding new features (voice, multi-image albums, or other media require a new
  Issue/ADR and security review). No mandatory image implementation work remains pending.

## Later update (2027-01-02)

P0.1 media deploy/live verification on the target host deployed release `ghost-linkd` built from
main `f5d64a4` with SQLite schema v9 unchanged (no migration), live-verified synthetic
multi-image albums and single PDF documents through the durable outbox, and verified `pdftotext`
26.12.0 as `ghostlink` under service hardening. Voice live verification failed and was postponed
by the owner; config was reverted to pre-media without `[voice]` and voice remains disabled/not
live-verified. The limits above describe the earlier `4b5f4a1` image deployment and are preserved
as historical. See the
[P0.1 media albums/PDF live report](2027-01-02-media-albums-pdf-live.md).

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, unit hardening, provisioning, and
  repeat checks.
- [Final production validation](2026-12-31-production-validation.md) — previous `53d9304`
  validation and `ProtectHome=read-only` fix; superseded for current binary/schema by this report.
- [Production configuration applied](2026-12-31-production-configuration.md) — provider,
  credential import, hybrid enablement, and trusted project ACLs.
- [Gate G4 live smoke](2026-12-31-gate-g4-smoke.md) — interactive mock-provider smoke, sleep/wake,
  and honest `systemd-inhibit` denial.
- [Operator runbook](../runbook.md) — hybrid state, handoff, triage, image limits/refusals, and
  credential hygiene.
- [Security model](../security.md) — invariant I13 and threat controls.
- [Architecture](../architecture.md) — image attachment data flow and schema v9.
- [Roadmap](../roadmap.md) — phase status and optional Phase 5.
