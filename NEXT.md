# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 3.4 завершён (Phase 3.4a trusted project/session context + Phase 3.4b `/models`/`/model` и
model line в `/status`; schema v6); Phase 3.2 завершён; Phase 2 завершён; Phase 1 завершён (Gate
G1 закрыт, live-run Phase 1.3 пройден); Phase 3.3 native Stop остаётся pending; ближайшие шаги
(1–3):

1. **[Live redeploy + production readiness]** Пересобрать/установить текущий main (Phase 3.4,
   schema v6) на целевом хосте, вручную перезапустить disabled units, проверить live
   форматированный вывод, busy-кнопки, `/cancel`, permission confirmations (Once/Always/Deny,
   TTL, sibling clearing), form/questions (option-кнопки, free text, Cancel, TTL expiry, document
   fallback) и work context/models (`/projects`/`/project`, `/sessions`/`/resume`,
   `/models`/`/model`, `/status` с project/session/model/pending counts) с mock provider; заменить
   mock provider на реального доверенного провайдера, решить судьбу test credentials, включения
   units/ротации.
2. **[Phase 4 + pending Phase 3.3]** Перейти к Phase 4 (streaming draft, outbox с retry/`retry_after`,
   recovery после restart/sleep, laptop/systemd ops) по roadmap; отдельно закрыть pending Phase 3.3
   native Stop (`can_stop`/`stopped_message_generation`), когда API/клиент это подтвердит.
3. **[Issue #33] Image attachments.** Поддержка изображений в Telegram-промптах, когда задача
   будет приоритизирована (остаётся в backlog).
