# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.4 завершён; Phase 1 завершён (Gate G1 закрыт, live-run Phase 1.3 пройден);
ближайшие шаги (1–3):

1. **[Phase 3.1] Permission confirmations.** Подписаться на события `permission.asked` /
   `permission.replied` и обрабатывать их вместо debug ignore: создавать `pending_actions` с TTL,
   отправлять полную команду и metadata (`resources[0]`) (слишком длинное — файлом до появления
   кнопок), кнопки Once / Always / Deny; Always сначала показывает точное правило `save[0]` для
   подтверждения; одноразовость + привязка к `from.id`/chat; `reject` очищает sibling
   confirmations/кнопки; ответ уходит в OpenCode через `reply_permission`, после выбора клавиатура
   снимается/отключается (`editMessageReplyMarkup`). Тесты: чужой пользователь, истёкший TTL,
   двойной клик, session-wide reject. Готово, когда реальный permission flow проходит против mock
   OpenCode (плюс сохраняются `/cancel` и остальные текущие сценарии).
2. **[Phase 3.2–3.4] Forms/questions + work context.** Обработка form events/answers/cancel;
   `/projects`/`/project`, `/sessions`/`/resume`, `/models`/`/model` только из доверенной
   конфигурации/OpenCode; более богатый `/status`. Готово, когда разрешённый пользователь может
   ответить на форму и переключить доверенные project/session/model против mock OpenCode.
3. **[Live redeploy + production readiness]** Пересобрать/установить текущий main на целевом
   хосте, вручную перезапустить disabled units, проверить live форматированный вывод, busy-кнопки и
   `/cancel` с mock provider; заменить mock provider на реального доверенного провайдера, решить
   судьбу test credentials/включения units и ротации. Issue #33 (image attachments) остаётся в
   backlog до приоритизации.
