# NEXT — GhostLink

Обновлено: 2026-12-30
Phase 4.1 завершён (throttled ephemeral streaming drafts: `sendMessageDraft`, throttle ≥1 с,
короткая безопасная строка статуса инструмента, лимит 4096 UTF-16, abort pending перед финальным
обычным сообщением; schema v6; mock-tested, 393 теста + 1 doctest); Phase 3.4 и его live redeploy
выполнены 2026-12-29 (main `33445d4`, schema v6, startup smoke с mock provider; временный стек
остановлен, units disabled; хост ещё не обновлён до Phase 4.1); Phase 3.3 native Stop остаётся
pending; Phase 2 и Phase 1 завершены (Gate G1 закрыт, live-run Phase 1.3 пройден); ближайшие шаги
(1–3):

1. **[Phase 4.2 Delivery / outbox]** Реализовать outbox в SQLite (следующая миграция схемы) с
   `retry_after` на HTTP 429, backoff/повторами после network loss и идемпотентностью; помнить,
   что неопределённый таймаут `sendMessage` может продублировать информационные сообщения, но
   никогда — действия/подтверждения; покрыть loopback mock-тестами; streaming drafts и финальный
   normal-message путь не ломать.
2. **[Phase 4.3–4.4 + pending Phase 3.3]** Recovery после restart/sleep (`message.date` stale
   confirmation, >24 ч gap, reconcile), laptop/systemd ops (`Restart=on-failure`, `WatchdogSec`,
   inhibit sleep, lid/power/network loss, уведомления) и отдельно native Stop
   (`can_stop`/`keep_on_stop`/`stopped_message_generation` с проверкой allowlisted `chat.id` и
   private chat); затем оценить Gate G4 и согласовать live redeploy.
3. **[Issue #33 + production readiness]** Держать backlog image attachments (#33) и
   production-readiness follow-ups: interactive owner-driven live Telegram smoke
   (permissions/forms/context/models/streaming), реальный доверенный провайдер вместо mock,
   судьба/ротация тестового токена и credentials, решение о включении
   `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled, временный стек
   остановлен); не заявлять live проверку Phase 4.1 до redeploy и smoke.
