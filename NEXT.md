# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `361124c`: включён русскоязычный гайд Issue #100 (PR #101) и смержены
media-изменения по ADR-0006 — Issue #93 multi-image albums (PR #96, `1a1650f`), Issue #94
single PDF documents (PR #97, `1ef394a`), Issue #95 opt-in voice messages (PR #98, `f5d64a4`),
schema v9 без миграции; ранее смержены ADR-0006, spike #88, health-check #87 и image
attachments #33. P0.1 deploy/live verification media-релиза выполнен на целевом хосте для
release `f5d64a4`: albums и PDF live-verified (альбом из 2 изображений; PDF 622 байта,
извлечено 47 символов; outbox delivered), schema v9; voice live gate не завершён и отложен
владельцем — конфиг возвращён к pre-media без `[voice]`, voice disabled, локальный TUI bridge
восстановлен active; `opencode.service` enabled+active, `ghost-linkd.service`
disabled/inactive (hybrid manual). Детальный отчёт P0.1 ещё предстоит оформить отдельным docs
PR (Issue #102 остаётся открытым). Issue #103 (docs-only, ветка
`docs/103-agents-model-switch-ban`) добавляет в `AGENTS.md` жёсткий запрет смены моделей без
явного предварительного разрешения владельца; PR открывается, ожидает 5 зелёных CI и ревью,
merge не выполнен; код/config/units/scripts/host не меняются. Phase 5 Cloudflare heartbeat
остаётся optional/not implemented.

Ближайшие шаги (1–3):

1. **[ADR-0007] Single-poller plan.** Подготовить и согласовать ADR-0007 с single-poller
   планом; docs/ADR, без изменений кода и ослабления инвариантов безопасности.

2. **[P0.3] Flaky SSE.** Исправить flaky SSE (P0.3) через отдельный Issue/PR с тестами; без
   scope creep и без изменений hardening/секретов.

3. **[P1.1] Schema v10 после ADR.** Планировать и реализовать schema v10 (P1.1) только после
   принятия ADR-0007; с тестами и обновлением документации.
