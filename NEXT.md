# NEXT — GhostLink

Обновлено: 2026-12-31
Live Phase 4 redeploy и non-interactive Gate G4 technical smoke выполнены 2026-12-30 (main
`03df7c2`, schema v8; отчёт `docs/isolation/2026-12-30-live-redeploy-4.md`), а Gate G4 live
verification завершена 2026-12-31: interactive owner-driven live Telegram smoke, laptop sleep/wake
и live `systemd-inhibit` probe (honest denial под hardened service user, hardening не ослаблен;
отчёт `docs/isolation/2026-12-31-gate-g4-smoke.md`). Временный стек и mock LLM остановлены, units
inactive и disabled, локальный Telegram TUI bridge владельца active. Phase 4.4, Phase 3.3,
Phase 4.3 (4.3a/4.3.1), 4.2 и 4.1 завершены; Phase 3.4 live redeploy выполнен 2026-12-29. Phase 2 и
Phase 1 завершены (Gate G1 закрыт). Production readiness не заявлена. Ближайшие шаги (1–3):

1. **[Production readiness] Принять и внедрить production-решения.** Заменить mock provider в
   `/etc/opencode/opencode.json` на реального доверенного провайдера с неизменным 10-rule
   permission baseline; решить ротацию/судьбу тестового бот-токена и credentials; решить,
   включать ли `ghost-linkd.service`/`opencode.service` при загрузке; оформить runbook для
   «бот молчит» и laptop ops (watchdog/restart/offline gap/inhibit) в `docs/`.
   Готово, когда: провайдер настроен и проверен, решения по ротации и enablement зафиксированы,
   runbook опубликован в `docs/` без секретов, hardening units не ослаблен, а `STATE.md`/`NEXT.md`
   отражают итог.

2. **[Follow-ups / systemd] Принять решения по `systemd-inhibit` и остановке `opencode.service`.**
   Выбрать между honest denial (`exit_code=Some(1)`, без sleep lock) и узким polkit-разрешением
   для hardened `ghostlink`; при желании убрать `ActiveState=failed`/`ExecMainStatus=143` после
   `systemctl stop opencode.service` (например, `SuccessExitStatus=143`). Hardening не ослаблять.
   Готово, когда: политика inhibit и решение по stop exit-code зафиксированы (при изменении unit
   или polkit — проверено на целевом хосте), документация/state обновлены, hardening сохранён.

3. **[Issue #33 + backlog] Держать backlog без расширения scope.** Сохранять Issue #33 (image
   attachments) и production-readiness follow-ups в backlog с явным приоритетом; не расширять
   scope Phase 4/Phase 5 без отдельного Issue. Готово, когда: Issue #33 и follow-ups остаются
   отслеживаемыми в backlog, новые задачи не добавлены в текущий этап без отдельного Issue, а
   документация и state-файлы согласованы между собой.
