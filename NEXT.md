# NEXT — GhostLink

Обновлено: 2026-12-30
Phase 4.2 завершён (durable Telegram outbox, schema v7: `retry_after` на HTTP 429, bounded
backoff/jitter для network loss/timeouts/5xx, startup recovery interrupted `sending`, HTML→plain
и document→chunks fallback, детерминированный dedupe финальных ответов, очистка terminal payload;
mock-tested, 416 тестов + 1 doctest). Phase 4.1 (throttled ephemeral streaming drafts) завершён
ранее; Phase 3.4 и его live redeploy выполнены 2026-12-29 (main `33445d4`, schema v6, startup
smoke с mock provider; временный стек остановлен, units disabled; хост ещё не обновлён до Phase
4.1/4.2 и остаётся на схеме v6). Phase 3.3 native Stop остаётся pending; Phase 2 и Phase 1
завершены (Gate G1 закрыт, live-run Phase 1.3 пройден); ближайшие шаги (1–3):

1. **[Phase 4.3 Recovery]** При старте сверять активные run и незакрытые подтверждения с
   OpenCode; сообщения старше N минут по `message.date` не исполнять молча, а переспрашивать;
   при простое >24 ч сообщать о возможной потере апдейтов. Учесть уже реализованные outbox
   recovery/dedupe и reconcile-семантику; не ломать one-time TTL actions и запрет авто-повтора
   prompt/действий; покрыть loopback mock-тестами (stale update, >24h gap, restart/reconcile).
2. **[Phase 4.4 + pending Phase 3.3]** Laptop/systemd ops (`Restart=on-failure`, `WatchdogSec`,
   inhibit sleep на время активного run, закрытие крышки/свет/сеть, уведомления о завершении/
   падении долгой задачи) и отдельно native Stop (`can_stop`/`keep_on_stop`/
   `stopped_message_generation` с проверкой allowlisted `chat.id` и private chat); затем оценить
   Gate G4 и согласовать live redeploy (миграция v6→v7 + smoke outbox worker).
3. **[Issue #33 + production readiness]** Держать backlog image attachments (#33) и
   production-readiness follow-ups: interactive owner-driven live Telegram smoke
   (permissions/forms/context/models/streaming/outbox), реальный доверенный провайдер вместо
   mock, судьба/ротация тестового токена и credentials, решение о включении
   `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled, временный стек
   остановлен); не заявлять live проверку Phase 4.1/4.2 до redeploy и smoke.
