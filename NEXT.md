# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `51a4884`: P1.1 schema v10 (Issue #109, PR #112, merge `51a4884`) и ранее P0.3
flaky SSE fix (Issue #107, PR #108) и принятый ADR-0007 (Issue #105, PR #106) — single-poller
архитектура и поглощение TUI bridge (schema v10, rate limits I15, меню, алиасы, fallback,
cutover/rollback); ранее — запрет смены моделей в `AGENTS.md` (Issue #103, PR #104), гайд
Issue #100 (PR #101) и media-изменения ADR-0006: Issue #93 albums (PR #96, `1a1650f`), Issue #94 PDF
(PR #97, `1ef394a`), Issue #95 opt-in voice (PR #98, `f5d64a4`), schema v9 без миграции;
смержены ADR-0006, spike #88, health-check #87, image attachments #33. P0.1 deploy/live
verification media-релиза выполнен на целевом хосте для release `f5d64a4`: albums и PDF
live-verified (альбом из 2 изображений; PDF 622 байта, извлечено 47 символов; outbox delivered),
schema v9; voice postponed/disabled (конфиг без `[voice]`, voice disabled), локальный TUI bridge
восстановлен active; `opencode.service` enabled+active, `ghost-linkd.service` disabled/inactive
(hybrid manual). Issue #109 (P1.1 schema v10) смержен в main `51a4884`. Issue #117 (P1.2, ветка
`feat/117-rate-limits`) реализовал optional `[rate_limits]`, memory-only ingress rate limits/I15
(bounded Message/Callback/Emergency buckets, continuous refill, album one-token reservation,
static warnings, poller integration before inbox/parse/backend/actions), тесты и документацию;
PR открывается/ожидает 5 зелёных CI и ревью, merge не выполнен. Хост не задеплоен и остаётся
`f5d64a4`/schema v9 до отдельного deploy-шага. Issue #102 (P0.1 detailed report) остаётся
открытым. Phase 5 Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P1.3 command-menu lifecycle]** После merge P1.2 PR Issue #117 (5 зелёных CI + ревью)
   реализовать отдельным Issue/PR P1.3 по ADR-0007 §6: scoped `setMyCommands` на startup/
   mode/command-list изменения, graceful-shutdown delete с bounded timeout, fallback clear,
   static logs/tests; без deploy на хост в этом шаге.

2. **[P1.4 bridge inbound/`/mode`]** Реализовать отдельным Issue/PR P1.4: per-chat `pult`/
   `bridge` (`/mode` в allowlisted private chat), bridge inbound через daemon pipeline,
   `└─ Отправлено из Telegram`, static guidance без bound session, outbox final answers,
   `/status`/`/help` fields и media parity; без menu/aliases/mirror scope creep.

3. **[P0.1 report #102]** Оформить детальный отчёт P0.1 отдельным docs PR (Issue #102 остаётся
   открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/disabled). Затем P1.5
   reverse mirror, P1.6 aliases/markers, P1.7 cutover/fallback safeguards и deploy schema v10,
   P1.8 security gate, P2.1–P2.3 по ADR-0007; без scope creep, model-смен и ослабления hardening.
