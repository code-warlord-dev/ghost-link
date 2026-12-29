# NEXT — GhostLink

Обновлено: 2026-12-30
Phase 4.3 завершён (2026-12-30): recovery part 1 (Phase 4.3a — stale Telegram confirmation
Send anyway / Discard с полным контентом/документом, one-time TTL `stale_message` action,
подтверждение через обычный fresh path; >24 ч offline gap отчёт через outbox только allowlisted
private chats с durable `runtime_state.last_poll_at` и per-incident dedupe) и recovery part 2
(Phase 4.3.1 — reconcile открытых подтверждений с OpenCode на startup/SSE reconnect:
session-scoped чтения pending permissions/forms, server-pending UI recovery через полный
UI/документ до кнопок/TTL/fail-closed, локальная invalidation/очистка отсутствующих на сервере
actions/forms без backend decision/cancel, сохранение прогресса/Always/siblings/submitting,
fail-safe на ошибках чтения; schema v8 без миграции; mock-tested, 467 тестов + 1 doctest).
Phase 4.2 (durable outbox, schema v7) и Phase 4.1 (streaming drafts) завершены ранее; Phase 3.4
и live redeploy выполнены 2026-12-29 (main `33445d4`, schema v6, startup smoke с mock provider;
временный стек остановлен, units disabled; хост не обновлён до Phase 4.1/4.2/4.3a/4.3.1 и
остаётся на схеме v6). Phase 3.3 native Stop, Phase 4.4 и Gate G4 pending; Phase 2 и Phase 1
завершены (Gate G1 закрыт, live-run Phase 1.3 пройден); ближайшие шаги (1–3):

1. **[Phase 4.4 + pending Phase 3.3]** Laptop/systemd ops (`Restart=on-failure`, `WatchdogSec`,
   inhibit sleep на время активного run, закрытие крышки/свет/сеть, уведомления о завершении/
   падении долгой задачи) и отдельно native Stop (`can_stop`/`keep_on_stop`/
   `stopped_message_generation` с проверкой allowlisted `chat.id` и private chat).
2. **[Gate G4 / live redeploy + production readiness]** Оценить Gate G4 после Phase 4.4 и
   согласовать live redeploy (пошаговая миграция v6→v7→v8 + smoke outbox/stale/gap/reconcile);
   interactive owner-driven live Telegram smoke (permissions/forms/context/models/streaming/
   outbox/stale/gap/reconcile), реальный доверенный провайдер вместо mock, судьба/ротация
   тестового токена и credentials, решение о включении `ghost-linkd.service`/`opencode.service`
   при загрузке (сейчас disabled, временный стек остановлен); не заявлять live проверку
   Phase 4.1/4.2/4.3a/4.3.1 до redeploy и smoke.
3. **[Issue #33 + backlog]** Держать backlog image attachments (#33) и production-readiness
   follow-ups; не расширять scope Phase 4 без отдельного Issue.
