# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 3.1 завершён; Phase 2 завершён; Phase 1 завершён (Gate G1 закрыт, live-run Phase 1.3 пройден);
ближайшие шаги (1–3):

1. **[Phase 3.2–3.4] Forms/questions + work context.** Обработка `form.created`/`form.replied`/
   `form.cancelled` (option-кнопки и свободный текстовый ответ, отмена) и команды контекста:
   `/projects`/`/project` только из доверенной конфигурации, `/sessions`/`/resume`, `/models`/
   `/model`, более богатый `/status` (pending confirmations, project, model). Готово, когда
   разрешённый пользователь может ответить на форму и переключить доверенные project/session/
   model против mock OpenCode.
2. **[Live redeploy + production readiness]** Пересобрать/установить текущий main на целевом
   хосте, вручную перезапустить disabled units, проверить live форматированный вывод, busy-кнопки,
   `/cancel` и permission confirmations (Once/Always/Deny, TTL, sibling clearing) с mock provider;
   заменить mock provider на реального доверенного провайдера, решить судьбу test credentials и
   включения units/ротации.
3. **[Issue #33] Image attachments.** Поддержка изображений в Telegram-промптах, когда задача
   будет приоритизирована (остаётся в backlog).
