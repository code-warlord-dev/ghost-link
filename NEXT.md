# NEXT — GhostLink

Обновлено: 2026-12-30
Live Phase 4 redeploy и non-interactive Gate G4 technical smoke выполнены 2026-12-30 (main
`03df7c2`, schema v8; временный стек и mock LLM остановлены, units disabled; отчёт
`docs/isolation/2026-12-30-live-redeploy-4.md`). Phase 4.4, Phase 3.3, Phase 4.3 (4.3a/4.3.1),
4.2 и 4.1 завершены; Phase 3.4 live redeploy выполнен 2026-12-29. **Gate G4 не закрыт**;
Phase 2 и Phase 1 завершены (Gate G1 закрыт). Ближайшие шаги (1–3):

1. **[Gate G4 / live checks] Провести оставшиеся live-проверки на целевом хосте с текущим
   binary/schema v8.** Выполнить interactive owner-driven live Telegram smoke Phase 3.3/4.1–4.4
   (streaming drafts, native Stop, durable outbox/`retry_after`, stale confirmation/gap,
   reconcile, permissions/forms/context/models); для этого согласовать эксклюзивное окно
   бот-токена или отдельный test token (handoff локального Telegram TUI bridge владельца), затем
   проверить laptop sleep/wake recovery и live `systemd-inhibit` под hardened `ghostlink` во
   время активного run (sleep lock или sanitized honest denial; hardening не ослаблять).
   Готово, когда: все три проверки выполнены на `03df7c2`/schema v8, результаты без секретов,
   реальных ID и контента переписки записаны в отчёт, а решение по Gate G4 (закрыт/что осталось)
   зафиксировано; production readiness не заявляется до закрытия Gate G4.

2. **[Production readiness] Принять и внедрить production-решения.** Заменить mock provider в
   `/etc/opencode/opencode.json` на реального доверенного провайдера с неизменным 10-rule
   permission baseline; решить судьбу/ротацию тестового бот-токена и credentials; решить,
   включать ли `ghost-linkd.service`/`opencode.service` при загрузке, и оформить runbook для
   «бот молчит»/laptop ops (watchdog/restart/offline gap/inhibit). Готово, когда: провайдер
   настроен и проверен, решения по ротации и enablement зафиксированы, runbook опубликован в
   `docs/` без секретов, hardening units не ослаблен, а `STATE.md`/`NEXT.md` отражают итог.

3. **[Issue #33 + backlog] Держать backlog без расширения scope.** Сохранять Issue #33 (image
   attachments) и production-readiness follow-ups в backlog с явным приоритетом; не расширять
   scope Phase 4/Phase 5 без отдельного Issue. Готово, когда: Issue #33 и follow-ups остаются
   отслеживаемыми в backlog, новые задачи не добавлены в текущий этап без отдельного Issue, а
   документация и state-файлы согласованы между собой.
