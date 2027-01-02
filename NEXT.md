# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `f38e79f`: включает P1.7 repository-side readiness (Issue #128, PR #130, merge
`f38e79f`) и P0.1 media deploy/live report (Issue #102, PR #127), а также P1.1–P1.6 code/tests:
P1.6 session aliases/durable switch markers (Issue #125, PR #126, `c957b0c`), P1.5 bounded reverse
TUI→Telegram mirror (Issue #123, PR #124, `6583ac5`), P1.4 pult/bridge modes и Telegram prompt
marker (Issue #121, PR #122, `0a3cf7e`), P1.3 scoped command-menu lifecycle (Issue #119, PR #120,
`60c92a1`), P1.2 ingress rate limits/I15 (Issue #117, PR #118, `7643024`), P1.1 schema v10
(Issue #109, PR #112, `51a4884`), P0.3 flaky SSE fix (PR #108), ADR-0007 (Issue #105, PR #106),
запрет смены моделей в `AGENTS.md` (Issue #103, PR #104), гайд Issue #100 (PR #101) и
media-изменения ADR-0006: Issue #93 albums (PR #96), Issue #94 PDF (PR #97), Issue #95 opt-in
voice (PR #98, `f5d64a4`), schema v9 без миграции; смержены ADR-0006, spike #88, health-check #87,
image attachments #33. P0.1 deploy/live verification выполнен на целевом хосте на release
`f5d64a4`/schema v9: albums и PDF live-verified на синтетических входах через durable outbox
(альбом из 2 изображений; PDF 622 байта, извлечено 47 символов), `pdftotext` 26.12.0 проверен как
`ghostlink` под service hardening; voice live gate не пройден и отложен владельцем (временная
проба failed: HTTP 404, затем empty/transient timeout; конфиг возвращён к pre-media без `[voice]`,
`640 root:ghostlink`, `voice_enabled=false`; voice disabled/not live-verified). Детальный отчёт:
`docs/isolation/2027-01-02-media-albums-pdf-live.md`.

Issue #129 (`docs/129-multibackend-backlog`, base main `f38e79f`) — docs-only PR в работе:
в `docs/backlog.md` добавлена будущая multi-backend архитектура (`AgentBackend` port + adapters,
Section 16, статус backlog/not implemented/not accepted/not scheduled; planning reference
Issue #129) и минимальные prerequisites/reuse notes; обновлены STATE/NEXT/CHANGELOG. Код/config/
schema/ADR acceptance/host не менялись; multi-backend — backlog only, без реализации и без
принятого ADR сейчас. PR закрывает Issue #129.

Issue #128 (`chore/128-p1-7-prep`, PR #130) смержен в main `f38e79f`: repository-side P1.7
readiness включает `scripts/health-check.py --mode {hybrid,cutover}`, cutover-тесты (50 tests OK)
и выделенный runbook раздел P1.7 cutover/reboot/fallback/rollback; это только repository
readiness. Фактические P1.7 host deploy/schema v10 migration/cutover/fallback script
update/reboot/rollback smoke, а также обязательные P1.5 manual mirror smoke и P1.6 pilot checklist
ещё не выполнены и ждут owner local-admin window. Хост остаётся `f5d64a4`/schema v9: P1.1–P1.6 и
P1.7 readiness присутствуют только в репозитории; `opencode.service` enabled+active,
`ghost-linkd.service` disabled/inactive (hybrid manual), локальный TUI bridge active; voice
disabled/отложен и не live-verified. P1.8 security gate и P2.1–P2.3 впереди; multi-backend
остаётся backlog-планом после завершения ADR-0007 и отдельного ADR. Phase 5 Cloudflare heartbeat
optional/not implemented.

Ближайшие шаги (1–3):

1. **[Local-admin P1.7 execution]** Провести в отдельном owner local-admin окне deploy
   P1.1–P1.6 по новому runbook разделу: preflight/backups (binary/unit/config/DB + verified
   pre-v10 backup), `--check-config` как `ghostlink`, quiet window остановка local bridge, pilot
   `ghost-linkd` с остановленным bridge, schema 10/migration/legacy attachment проверки,
   обязательные P1.5 manual mirror smoke и P1.6 alias/marker pilot checklist, cutover
   (`disable --now` bridge, `enable --now` ghost-linkd), `health-check.py --mode cutover --db ...`
   PASS, reboot smoke, fallback script safeguards update/manual smoke, rollback проверка; только
   local admin console, без scope creep, model-смен, voice-включения и ослабления hardening; до
   этого хост остаётся `f5d64a4`/schema v9/hybrid, voice disabled.

2. **[P1.8 security gate]** Пройти финальный security gate I1–I15 с обновлёнными evidence по
   aliases/switch markers (chat/project scoping, exact path validation, static errors, marker
   isolation, log/SQLite scans), cutover/fallback safeguards и остальным P1-изменениям; без
   ослабления hardening и без voice-включения без отдельного opt-in/live-гейта.

3. **[P2.1–P2.3]** После cutover выполнить ProtectHome symlink edge-case verification (P2.1),
   systemd-inhibit honest-denial policy confirmation (P2.2) и docs/health-check cleanup (P2.3) по
   ADR-0007; optional Phase 5 Cloudflare heartbeat остаётся optional/not implemented, новые фичи
   — только через отдельные Issue/ADR/security review.
