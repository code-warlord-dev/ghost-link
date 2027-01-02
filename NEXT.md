# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `379287c`: принят ADR-0007 (Issue #105, PR #106) — single-poller архитектура
и поглощение TUI bridge (schema v10, rate limits I15, меню, алиасы, fallback, cutover/
rollback); ранее — запрет смены моделей в `AGENTS.md` (Issue #103, PR #104), гайд Issue #100
(PR #101) и media-изменения ADR-0006: Issue #93 albums (PR #96, `1a1650f`), Issue #94 PDF
(PR #97, `1ef394a`), Issue #95 opt-in voice (PR #98, `f5d64a4`), schema v9 без миграции;
смержены ADR-0006, spike #88, health-check #87, image attachments #33. P0.1 deploy/live
verification media-релиза выполнен на целевом хосте для release `f5d64a4`: albums и PDF
live-verified (альбом из 2 изображений; PDF 622 байта, извлечено 47 символов; outbox
delivered), schema v9; voice postponed/disabled (конфиг без `[voice]`, voice disabled),
локальный TUI bridge восстановлен active; `opencode.service` enabled+active,
`ghost-linkd.service` disabled/inactive (hybrid manual). Issue #107 (P0.3, ветка
`fix/107-flaky-sse-reconnect`) стабилизировал flaky SSE reconnect тест (гонка с mock
active-session reconcile); targeted 200x parallel + 100x sequential passed; PR открывается,
ожидает 5 зелёных CI и ревью, merge не выполнен; production-код не менялся. Issue #102
(P0.1 detailed report) остаётся открытым. Phase 5 Cloudflare heartbeat optional/not
implemented.

Ближайшие шаги (1–3):

1. **[P0.3 → P1.1] Merge/review flaky SSE fix #107, затем schema v10.** После ревью и merge
   PR Issue #107 (сейчас не смержен) начать P1.1 schema v10 по принятому ADR-0007; без scope
   creep и без изменений hardening/секретов.

2. **[P1.1] Schema v10.** Реализовать schema v10 (P1.1): транзакционная миграция v9→v10 с
   mandatory verified pre-migration backup, `integrity_check`/`quick_check`/row counts/legacy
   `attachment_json` read verification, health-check default 10 + `--expected-schema 9`, тесты
   и документация.

3. **[P0.1 report #102, затем P1.2–P1.8/P2]** Оформить детальный отчёт P0.1 отдельным docs PR
   (Issue #102 остаётся открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/
   disabled), затем выполнять P1.2 rate limits/I15, P1.3 menu, P1.4 bridge inbound, P1.5
   reverse mirror, P1.6 aliases/markers, P1.7 cutover/fallback, P1.8 security gate и P2.1–P2.3
   отдельными Issue/PR по ADR-0007.
