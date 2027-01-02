# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `c957b0c`: P1.6 session aliases and durable switch markers (Issue #125, PR #126)
смержен; ранее P1.5 bounded reverse TUI→Telegram mirror (Issue #123, PR #124, `6583ac5`), P1.4
pult/bridge modes и Telegram prompt marker (Issue #121, PR #122, `0a3cf7e`), P1.3 scoped
command-menu lifecycle (Issue #119, PR #120, `60c92a1`), P1.2 ingress rate limits/I15
(Issue #117, PR #118, `7643024`), P1.1 schema v10 (Issue #109, PR #112, `51a4884`), P0.3 flaky
SSE fix (PR #108), ADR-0007 (Issue #105, PR #106), запрет смены моделей в `AGENTS.md`
(Issue #103, PR #104), гайд Issue #100 (PR #101) и media-изменения ADR-0006: Issue #93 albums
(PR #96), Issue #94 PDF (PR #97), Issue #95 opt-in voice (PR #98, `f5d64a4`), schema v9 без
миграции; смержены ADR-0006, spike #88, health-check #87, image attachments #33. P0.1 deploy/live verification
выполнен на целевом хосте на release `f5d64a4`/schema v9: albums и PDF live-verified на
синтетических входах через durable outbox (альбом из 2 изображений; PDF 622 байта, извлечено
47 символов), `pdftotext` 26.12.0 проверен как `ghostlink` под service hardening. Voice live
gate не пройден и отложен владельцем: временная проба failed (HTTP 404, затем empty/transient
timeout), конфиг возвращён к pre-media без `[voice]` (`640 root:ghostlink`,
`voice_enabled=false`), voice disabled/not live-verified. Детальный отчёт
`docs/isolation/2027-01-02-media-albums-pdf-live.md` оформлен; Issue #102 закрывается
docs-only PR (открывается/ожидает 5 зелёных CI и ревью, merge не выполнен). Хост остаётся
`f5d64a4`/schema v9: P1.1–P1.6 присутствуют только в коде/тестах/документации репозитория и не
задеплоены; P1.5 manual mirror smoke и P1.6 pilot checklist обязательны после deploy до cutover
и ещё не выполнены. Локальный TUI bridge active, `opencode.service` enabled+active,
`ghost-linkd.service` disabled/inactive (hybrid manual); voice disabled/отложен и не
live-verified. P1.7 cutover/deploy не выполнен; P1.8 security gate и P2.1–P2.3 впереди. Phase 5
Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P1.7 cutover/deploy и manual mirror/aliases smoke]** Провести отдельный local-admin
   deploy schema v10/rate limits/menu/bridge modes/reverse mirror/aliases+switch markers с
   backup/rollback по ADR-0007, затем обязательный P1.5 manual mirror smoke и P1.6 pilot
   checklist (aliases/validation/labels/markers/outbox/logs) по `docs/runbook.md`, P1.7
   cutover/fallback safeguards (включая fallback clear меню и single-poller safeguards); без
   scope creep, model-смен, voice-включения и ослабления hardening; хост до этого остаётся
   `f5d64a4`/schema v9.

2. **[P1.8 security gate]** Пройти финальный security gate I1–I15 с обновлёнными evidence по
   aliases/switch markers (chat/project scoping, exact path validation, static errors, marker
   isolation, log/SQLite scans) и остальным P1-изменениям; без ослабления hardening и без
   voice-включения без отдельного opt-in/live-гейта.

3. **[P2.1–P2.3]** После cutover выполнить ProtectHome symlink edge-case verification (P2.1),
   systemd-inhibit honest-denial policy confirmation (P2.2) и docs/health-check cleanup (P2.3) по
   ADR-0007; optional Phase 5 Cloudflare heartbeat остаётся optional/not implemented, новые фичи
   — только через отдельные Issue/ADR/security review.
