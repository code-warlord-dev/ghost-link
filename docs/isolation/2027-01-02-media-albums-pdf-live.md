# Media albums and PDF deploy and live verification (2027-01-02)

- **Date:** 2027-01-02
- **Status:** P0.1 media deploy/live verification completed on the target host (Issue #102):
  release `ghost-linkd` built from main `f5d64a4` (multi-image albums, single PDF documents,
  opt-in voice; the later docs-only guide `361124c` did not alter code) deployed, with
  multi-image albums and single PDF documents live-verified on synthetic input and SQLite schema
  v9 unchanged. Voice live verification was **not** completed: the temporary probe failed, the
  owner postponed voice, and voice configuration was reverted to the pre-media state without
  `[voice]` (voice remains disabled by default and not live-verified). This is a bounded
  synthetic live verification, not a full production-readiness claim; limits and follow-ups are
  listed below. This docs-only PR closes P0.1 report Issue #102.
- **Environment:** Linux target host with systemd; separate OS users `ghostlink` (daemon) and
  `agent` (OpenCode); production provider model remains `opencode-go/deepseek-v4.1-flash`;
  unchanged 10-rule OpenCode permission baseline and no `--auto`; `ghost-linkd.service` retained
  `ProtectHome=read-only` and the existing hardening; `ghost-linkd.service` remains disabled and
  inactive (hybrid manual), `opencode.service` is enabled and active (unauthenticated loopback
  health returned HTTP 401), and the owner's local Telegram TUI bridge outside this repository
  is active.
- **Deployed artifact:** release `ghost-linkd` built from main `f5d64a4` (media release: albums,
  PDF, opt-in voice; the docs-only guide later `361124c` did not alter code); installed binary
  SHA256 `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`. Root-only backups
  under `/var/backups/ghostlink-4/`: `ghost-linkd.pre-f5d64a4`, `ghost-link.toml.pre-media`, and
  `ghost-link.db.pre-media`. No hardening changes: the installed unit retained
  `ProtectHome=read-only` and existing hardening. No schema migration (SQLite schema v9
  unchanged); config/unit/OpenCode permission baseline unchanged (10-rule baseline, no
  `--auto`; production provider model remains `opencode-go/deepseek-v4.1-flash`).
- **Scope:** deploy the `f5d64a4` media release and run bounded synthetic live verification for
  multi-image albums and single PDF documents; verify `pdftotext` as the hardened `ghostlink`
  service user; attempt the opt-in voice gate, then revert voice config after the failed probe;
  run payload/leak scans and read-only health checks, stop `ghost-linkd` gracefully, and restore
  the hybrid service/bridge state. This docs-only report does not modify code, config, units,
  scripts, or host state. During P0.1, no hardening, schema, or permission-baseline changes were
  made, and no temporary host changes remain beyond the restored pre-media config (the deployed
  release binary is `f5d64a4`).
- **Credentials/privacy:** sanitized report; only synthetic inputs are referenced (two synthetic
  images, a synthetic 622-byte PDF, and a temporary synthetic voice probe). No real IDs,
  hostnames, personal paths, tokens, secrets, configuration values, message content, temporary
  voice model IDs, raw logs, or backups are published; root-only backups remain outside the
  repository.

## Deployed artifact, backups, and host baseline

- Release `ghost-linkd` built from main `f5d64a4` (media release: albums, PDF, opt-in voice).
  The later docs-only guide `361124c` did not alter code. Deployed binary SHA256:
  `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`.
- Root-only backups under `/var/backups/ghostlink-4/`: previous binary
  `ghost-linkd.pre-f5d64a4`, pre-media config `ghost-link.toml.pre-media`, and pre-media database
  `ghost-link.db.pre-media`.
- No hardening changes: the installed `ghost-linkd.service` retained `ProtectHome=read-only` and
  the existing hardening lines. No schema migration was required; SQLite schema remains v9.
- Config/unit/OpenCode permission baseline unchanged: 10-rule permission baseline, no `--auto`,
  and production provider model remains `opencode-go/deepseek-v4.1-flash`.

## `pdftotext` verification

`pdftotext` 26.12.0 was verified executable and working as OS user `ghostlink` under service
hardening for the local PDF extraction path.

## Live verification

### Multi-image albums

| Check | Observed | Status |
| --- | --- | --- |
| Synthetic two-image album | Accepted as one ordered prompt (no IDs/content recorded) | PASS |
| Final answer delivery | Delivered through the durable outbox (no IDs/content recorded) | PASS |

### Single PDF documents

| Check | Observed | Status |
| --- | --- | --- |
| Synthetic PDF input | Synthetic 622-byte PDF processed | PASS |
| Local bounded extraction | Produced 47 characters | PASS |
| Prompt acceptance | Prompt accepted | PASS |
| Final answer delivery | Delivered through the durable outbox (no IDs/content recorded) | PASS |

### Voice gate outcome

Voice live verification was **not** completed or passed; the owner postponed voice.

- The temporary voice transcription probe failed (HTTP 404, then empty/transient timeout).
- Voice configuration was reverted to the pre-media state without `[voice]`; config is
  `640 root:ghostlink` and `voice_enabled=false`.
- Voice remains disabled by default and not live-verified. No model switch remains and the
  production provider model is unchanged. Temporary model IDs and configuration values are not
  recorded here.
- Voice requires explicit owner opt-in plus a separate live gate before enabling.

## Cleanup and final state

| Check | Observed | Status |
| --- | --- | --- |
| Graceful stop | `ghost-linkd` stopped gracefully; `clean_shutdown=1`; active runs 0 | PASS |
| Durable outbox | All 56 rows `done` | PASS |
| Schema and attachment metadata | Schema v9 unchanged (no migration); attachment metadata rows 7 (`image:3`, `pdf:2`, `voice:2`) | PASS |
| Payload and leak scans | Bad payload/base64/data-URL counts `[0,0,0]`; journal payload scan 0 findings/leaks | PASS |
| Privileged read-only health check | All PASS: schema 9 expected, `PRAGMA quick_check` ok, `clean_shutdown` consistent, active runs 0, outbox pending/sending 0, attachment metadata 7 / 0 base64-data-URL patterns | PASS |
| Owner read-only health check | PASS: `opencode.service` active+enabled, `ghost-linkd.service` disabled+inactive, local bridge active | PASS |
| Final services | `opencode.service` enabled+active (unauthenticated loopback health 401); `ghost-linkd.service` disabled+inactive (hybrid manual); owner local TUI bridge active | PASS |
| Host state | No host changes left beyond restored pre-media config; no hardening/schema/permission-baseline changes | PASS |

## Limits and follow-ups

- **Bounded smoke:** synthetic inputs only in a bounded verification window; this does not claim
  full production readiness.
- **Voice not live-verified:** voice remains disabled and postponed. The temporary probe failed
  (HTTP 404, then empty/transient timeout), config was reverted to pre-media without `[voice]`
  (`640 root:ghostlink`, `voice_enabled=false`), and no model switch remains. Voice requires
  explicit owner opt-in and a separate live gate before enabling.
- **Host vs repository:** the host remains release `f5d64a4`/schema v9. Repository main `c957b0c`
  includes ADR-0007 P1.1–P1.6 implemented in repository code/tests (schema v10
  store/health-check, rate limits/I15, menu lifecycle, pult/bridge modes, reverse mirror,
  aliases/switch markers) but NOT deployed. The P1.5 manual mirror smoke and P1.6 pilot checklist
  are pending deploy; P1.7 cutover/deploy, P1.8 security gate, and P2.1–P2.3 are pending; voice
  remains disabled/postponed; optional Phase 5 is not implemented.
- **Report issue:** this docs-only PR is the P0.1 report deliverable for Issue #102 and closes
  it. No code/config/unit/script/host changes are included.
- **Later update (2027-01-02):** P1.7 subsequently deployed release from main `d1f1e43`/schema
  v10, migrated v9→v10 with verified pre-v10 backup, completed the P1.5/P1.6 manual smoke in the
  P1.7 pilot, cut over to `ghost-linkd` as sole poller (owner bridge inactive+disabled, legacy
  port `49374` retired, owner TUI routed to `4096`), and passed fallback/reboot checks; voice
  remains disabled/postponed with no `[voice]`. See the
  [P1.7 host cutover/reboot report](2027-01-02-p17-cutover-reboot.md).

## Related documents

- [Isolation and sandbox](../isolation.md) — OS users, unit hardening, provisioning, and repeat
  checks.
- [Operator runbook](../runbook.md) — hybrid state, health checks, media limits, and voice
  enablement gate.
- [Security model](../security.md) — invariants I13/I14 and threat controls.
- [Configuration](../configuration.md) — media limits, `poppler-utils`, and `[voice]` opt-in.
- [Roadmap](../roadmap.md) — phase status and remaining P1/P2 work.
- [ADR-0007: Single-poller architecture and TUI bridge absorption](../adr/0007-single-poller-and-bridge-absorption.md)
  — single-poller plan and P0.1/P1 status.
- [Image attachments deploy and live verification](2026-12-31-image-attachments-live.md) —
  earlier `4b5f4a1`/schema v9 image deployment and live report.
- [Hybrid read-only health check](2026-12-31-hybrid-health-check.md) — read-only health-check
  tooling and earlier evidence.
- [Owner guide: bridge, ghost-linkd, and session selection](../../Мост_и_ghost-linkd.md) — current
  host/repository state and handoff guidance.
