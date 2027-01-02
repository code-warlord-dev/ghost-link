# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `c5010c3`: P0.3 flaky SSE fix (Issue #107, PR #108) и ранее принятый ADR-0007
(Issue #105, PR #106) — single-poller архитектура и поглощение TUI bridge (schema v10, rate
limits I15, меню, алиасы, fallback, cutover/rollback); ранее — запрет смены моделей в
`AGENTS.md` (Issue #103, PR #104), гайд Issue #100 (PR #101) и media-изменения ADR-0006:
Issue #93 albums (PR #96, `1a1650f`), Issue #94 PDF (PR #97, `1ef394a`), Issue #95 opt-in voice
(PR #98, `f5d64a4`), schema v9 без миграции; смержены ADR-0006, spike #88, health-check #87,
image attachments #33. P0.1 deploy/live verification media-релиза выполнен на целевом хосте для
release `f5d64a4`: albums и PDF live-verified (альбом из 2 изображений; PDF 622 байта,
извлечено 47 символов; outbox delivered), schema v9; voice postponed/disabled (конфиг без
`[voice]`, voice disabled), локальный TUI bridge восстановлен active; `opencode.service`
enabled+active, `ghost-linkd.service` disabled/inactive (hybrid manual). Issue #109 (P1.1,
ветка `feat/109-schema-v10`) реализовал schema v10 state scaffolding (`chat_settings`,
`session_aliases`, session-aware `bridge_cursors`), обязательный verified pre-v10 backup и
транзакционную v9→v10 миграцию с post-check integrity/quick/row counts/legacy attachment
decode, health-check default 10 с `--expected-schema 9`, тесты и документацию; PR открывается,
ожидает 5 зелёных CI и ревью, merge не выполнен. Хост не задеплоен и остаётся
`f5d64a4`/schema v9 до отдельного deploy-шага. Issue #102 (P0.1 detailed report) остаётся
открытым. Phase 5 Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P1.1 → merge] Review/merge schema v10 PR Issue #109.** После 5 зелёных CI и ревью
   смержить PR `feat/109-schema-v10` (`chat_settings`/`session_aliases`/`bridge_cursors`,
   verified pre-v10 backup, transactional migration checks, health-check default 10 +
   `--expected-schema 9`); деплой на хост не выполняется в этом шаге, хост остаётся
   `f5d64a4`/schema v9 до отдельного deploy-этапа.

2. **[P0.1 report #102]** Оформить детальный отчёт P0.1 отдельным docs PR (Issue #102 остаётся
   открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/disabled).

3. **[P1.2–P1.8/P2 по ADR-0007]** Выполнять отдельными Issue/PR: P1.2 rate limits/I15, P1.3
   command-menu lifecycle, P1.4 bridge inbound/`/mode`, P1.5 reverse mirror с session-aware
   cursors, P1.6 aliases/markers, P1.7 cutover/fallback safeguards и deploy schema v10,
   P1.8 security gate, затем P2.1–P2.3; без scope creep, model-смен и ослабления hardening.
