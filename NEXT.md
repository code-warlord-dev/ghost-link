# NEXT — GhostLink

Обновлено: 2026-12-30
Phase 4.4 laptop/systemd operations завершён (2026-12-30, Issue #58, code/config/mock-tested,
schema v8 без миграции): dependency-free `sd_notify` (`READY=1`/`STOPPING=1`/`WATCHDOG=1`,
`NOTIFY_SOCKET` path/abstract, `WATCHDOG_USEC`/`WATCHDOG_PID`, безопасный интервал, статичные
one-time warn-логи), graceful SIGTERM/SIGINT shutdown с отменой poll/SSE loops и остановкой
фоновых задач, best-effort `systemd-inhibit --what=sleep --who=GhostLink --why="Active OpenCode
run" --mode=block cat` на время активного run (piped stdin, очищенный env/minimal PATH,
release/reap на idle/shutdown, retry только на следующем idle→active), crash marker
`clean_shutdown`/`last_started_at` в `runtime_state` и одно дедуплицированное content-free
restart notice на allowlisted private chats через outbox после unclean exit; unit:
`Type=notify`, `NotifyAccess=main`, `WatchdogSec=60`, `TimeoutStartSec=30`, `TimeoutStopSec=20`,
`Restart=on-failure` сохранён, hardening не ослаблен; `opencode.service` без изменений
(`Type=simple`/`Restart=on-failure`, OpenCode 2.7.0 не шлёт `sd_notify`). Тесты: 508 тестов +
1 doctest (+27 daemon unit, 262→289). Phase 3.3 native draft Stop, Phase 4.3 (4.3a/4.3.1),
4.2 (schema v7) и 4.1 завершены ранее 2026-12-30; Phase 3.4 и live redeploy выполнены 2026-12-29
(main `33445d4`, schema v6, startup smoke с mock provider; временный стек остановлен, units
disabled; хост не обновлён до Phase 3.3/4.1–4.4 и остаётся на схеме v6). Gate G4 не закрыт:
live-проверка kill -9/watchdog restart, OpenCode restart, laptop sleep/wake и поведение
`systemd-inhibit` под hardened unit ещё впереди. Phase 2 и Phase 1 завершены (Gate G1 закрыт,
live-run Phase 1.3 пройден); ближайшие шаги (1–3):

1. **[Gate G4 / live redeploy + production readiness]** Согласовать и выполнить live redeploy
   current main (schema v8): установить новый `ghost-linkd` и обновлённые units, мигрировать
   SQLite v6→v7→v8, пройти smoke для Phase 3.3/4.1/4.2/4.3a/4.3.1/4.4 (streaming drafts, native
   Stop, durable outbox/retry_after, stale/gap, reconcile, notify/READY/watchdog, graceful stop,
   crash notice, `systemd-analyze verify`); провести live-проверку Gate G4 (`kill -9`/watchdog
   restart, OpenCode restart, laptop sleep/wake, проверка `systemd-inhibit` или его sanitized
   отказа под service-пользователем); interactive owner-driven live Telegram smoke
   (permissions/forms/context/models/streaming/native Stop/outbox/stale/gap/reconcile), реальный
   доверенный провайдер вместо mock, судьба/ротация тестового токена и credentials, решение о
   включении `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled, временный
   стек остановлен); не заявлять закрытие Gate G4 и live-проверку Phase 3.3/4.1–4.4 до redeploy
   и smoke.
2. **[Production readiness]** Закрыть оставшиеся решения по секретам/провайдеру, unit enablement
   и runbook для «бот молчит»/laptop ops (watchdog/restart/offline gap/inhibit); сохранять
   hardening units и не ослаблять polkit/systemd ограничения без отдельного security review.
3. **[Issue #33 + backlog]** Держать backlog image attachments (#33) и production-readiness
   follow-ups; не расширять scope Phase 4/Phase 5 без отдельного Issue.
