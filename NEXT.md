# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 3.4a завершён (trusted project/session context, schema v6); Phase 3.2 завершён; Phase 2
завершён; Phase 1 завершён (Gate G1 закрыт, live-run Phase 1.3 пройден); Phase 3.3 native Stop
остаётся pending; ближайшие шаги (1–3):

1. **[Phase 3.4b] Models и финальный `/status`.** Добавить `/models`/`/model` для текущей сессии
   и строку model в `/status`, завершив Phase 3.4 (work context). Готово, когда разрешённый
   пользователь может переключить доверенные project/session/model против mock OpenCode, а
   `/status` отражает контекст, model и pending confirmations/forms.
2. **[Live redeploy + production readiness]** Пересобрать/установить текущий main (Phase
   3.1–3.4a) на целевом хосте, вручную перезапустить disabled units, проверить live
   форматированный вывод, busy-кнопки, `/cancel`, permission confirmations (Once/Always/Deny,
   TTL, sibling clearing), form/questions (option-кнопки, free text, Cancel, TTL expiry, document
   fallback) и work context (`/projects`/`/project`, `/sessions`/`/resume`, `/status`) с mock
   provider; заменить mock provider на реального доверенного провайдера, решить судьбу test
   credentials, включения units/ротации.
3. **[Issue #33] Image attachments.** Поддержка изображений в Telegram-промптах, когда задача
   будет приоритизирована (остаётся в backlog).
