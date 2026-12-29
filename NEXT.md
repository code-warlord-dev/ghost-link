# NEXT — GhostLink

Обновлено: 2026-12-30
Phase 3.3 native draft Stop завершён (2026-12-30, Issue #56, mock-tested, schema v8 без
миграции): streaming drafts шлют `can_stop: true`/`keep_on_stop: true`; typed
`stopped_message_generation` (без `from.id`/raw payload) проходит pure admission по allowlisted
private numeric `chat.id` + положительному `draft_id`; poller не пишет inbox, rejected молча
двигает offset, accepted вызывает `Dialogue::handle_stopped_generation(chat_id, draft_id)` до
acknowledge; только active run с `id == draft_id` и `run.chat_id == chat_id` останавливается;
per-run claim даёт максимум один interrupt (`?resume=false`), drafts подавляются, очередь
очищается на успехе (как `/cancel`), немедленного reply нет, терминальный `RUN_ABORTED_NOTICE`
приходит из interrupted event/reconcile; ошибка interrupt оставляет run/очередь, логирует
только ID/static error kind/status, шлёт одно static outbox notice и не повторяется
автоматически. Тесты: 481 тест + 1 doctest (+14). Phase 4.3 (4.3a/4.3.1) завершён ранее
2026-12-30; Phase 4.2 (durable outbox, schema v7) и Phase 4.1 (streaming drafts) завершены
ранее; Phase 3.4 и live redeploy выполнены 2026-12-29 (main `33445d4`, schema v6, startup smoke
с mock provider; временный стек остановлен, units disabled; хост не обновлён до Phase
3.3/4.1/4.2/4.3a/4.3.1 и остаётся на схеме v6). Phase 4.4 и Gate G4 pending; Phase 2 и Phase 1
завершены (Gate G1 закрыт, live-run Phase 1.3 пройден); ближайшие шаги (1–3):

1. **[Phase 4.4]** Laptop/systemd ops (`Restart=on-failure`, `WatchdogSec`, inhibit sleep на
   время активного run, закрытие крышки/свет/сеть, уведомления о завершении/падении долгой
   задачи).
2. **[Gate G4 / live redeploy + production readiness]** Оценить Gate G4 после Phase 4.4 и
   согласовать live redeploy (пошаговая миграция v6→v7→v8 + smoke outbox/stale/gap/reconcile/
   native draft Stop); interactive owner-driven live Telegram smoke (permissions/forms/context/
   models/streaming/native Stop/outbox/stale/gap/reconcile), реальный доверенный провайдер
   вместо mock, судьба/ротация тестового токена и credentials, решение о включении
   `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled, временный стек
   остановлен); не заявлять live проверку Phase 3.3/4.1/4.2/4.3a/4.3.1 до redeploy и smoke.
3. **[Issue #33 + backlog]** Держать backlog image attachments (#33) и production-readiness
   follow-ups; не расширять scope Phase 4 без отдельного Issue.
