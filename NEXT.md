# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 3.2 завершён; Phase 2 завершён; Phase 1 завершён (Gate G1 закрыт, live-run Phase 1.3
пройден); Phase 3.3 native Stop остаётся pending; ближайшие шаги (1–3):

1. **[Phase 3.4] Work context.** Добавить `/projects`/`/project` только из доверенной
   конфигурации (никаких пользовательских путей), `/sessions`/`/resume`, `/models`/`/model` и
   более богатый `/status` (backend, active run, pending permissions/forms, project, model).
   Готово, когда разрешённый пользователь может переключить доверенные project/session/model
   против mock OpenCode, а `/status` отражает контекст и pending confirmations/forms.
2. **[Live redeploy + production readiness]** Пересобрать/установить текущий main на целевом
   хосте, вручную перезапустить disabled units, проверить live форматированный вывод, busy-кнопки,
   `/cancel`, permission confirmations (Once/Always/Deny, TTL, sibling clearing) и form/questions
   (option-кнопки, free text, Cancel, TTL expiry, document fallback) с mock provider; заменить mock
   provider на реального доверенного провайдера, решить судьбу test credentials, включения
   units/ротации.
3. **[Issue #33] Image attachments.** Поддержка изображений в Telegram-промптах, когда задача
   будет приоритизирована (остаётся в backlog).
