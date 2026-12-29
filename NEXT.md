# NEXT — GhostLink

Обновлено: 2026-12-30
Phase 4.3a завершён (recovery part 1: stale Telegram confirmation Send anyway / Discard с полным
контентом/документом, one-time TTL `stale_message` action, подтверждение через обычный fresh
path; >24 ч offline gap отчёт через outbox только allowlisted private chat(s) с durable
`runtime_state.last_poll_at` и per-incident dedupe; schema v8; mock-tested, 441 тест + 1 doctest).
Phase 4.2 (durable outbox, schema v7) и Phase 4.1 (streaming drafts) завершены ранее; Phase 3.4
и live redeploy выполнены 2026-12-29 (main `33445d4`, schema v6, startup smoke с mock provider;
временный стек остановлен, units disabled; хост не обновлён до Phase 4.1/4.2/4.3a и остаётся на
схеме v6). Phase 3.3 native Stop, Phase 4.3.1 и Phase 4.4 pending; Phase 2 и Phase 1 завершены
(Gate G1 закрыт, live-run Phase 1.3 пройден); ближайшие шаги (1–3):

1. **[Phase 4.3.1 Recovery]** При старте/reconnect сверять открытые подтверждения с OpenCode:
   pending permissions/forms на reconnect/startup, invalidation/UI recovery (очистка/устаревание
   кнопок, reconcile-семантика), не ломая one-time TTL actions, outbox dedupe и запрет
   авто-повтора prompt/действий; покрыть loopback mock-тестами (restart/reconnect/reconcile,
   stale keyboards).
2. **[Phase 4.4 + pending Phase 3.3]** Laptop/systemd ops (`Restart=on-failure`, `WatchdogSec`,
   inhibit sleep на время активного run, закрытие крышки/свет/сеть, уведомления о завершении/
   падении долгой задачи) и отдельно native Stop (`can_stop`/`keep_on_stop`/
   `stopped_message_generation` с проверкой allowlisted `chat.id` и private chat); затем оценить
   Gate G4 и согласовать live redeploy (пошаговая миграция v6→v7→v8 + smoke outbox/stale/gap).
3. **[Issue #33 + production readiness]** Держать backlog image attachments (#33) и
   production-readiness follow-ups: interactive owner-driven live Telegram smoke
   (permissions/forms/context/models/streaming/outbox/stale/gap), реальный доверенный провайдер
   вместо mock, судьба/ротация тестового токена и credentials, решение о включении
   `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled, временный стек
   остановлен); не заявлять live проверку Phase 4.1/4.2/4.3a до redeploy и smoke.
