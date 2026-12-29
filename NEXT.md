# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 3.4 завершён (Phase 3.4a trusted project/session context + Phase 3.4b `/models`/`/model` и
model line в `/status`; schema v6); live redeploy Phase 3.4 на целевой хост выполнен 2026-12-29
(main `33445d4`: binary/units обновлены, schema v3→v6, startup smoke с mock provider; временный
стек остановлен, units disabled); Phase 3.2 завершён; Phase 2 завершён; Phase 1 завершён (Gate
G1 закрыт, live-run Phase 1.3 пройден); Phase 3.3 native Stop остаётся pending; ближайшие шаги
(1–3):

1. **[Production readiness после redeploy]** Провести interactive owner-driven live Telegram
   smoke для permission confirmations (Once/Always/Deny, TTL, sibling clearing), form/questions
   (option-кнопки, free text, Cancel, TTL), work context (`/projects`/`/project`,
   `/sessions`/`/resume`) и models (`/models`/`/model`, строка `Model:` в `/status`) с mock
   provider в согласованное окно Telegram или с отдельным test token (учитывать cold-start
   warm-up `/models`); заменить mock provider в `/etc/opencode/opencode.json` на реального
   доверенного провайдера с неизменным 10-rule baseline; решить судьбу/ротацию тестового
   бот-токена и credentials (секреты не печатать/не коммитить) и включение
   `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled, временный стек
   остановлен).
2. **[Phase 4 + pending Phase 3.3]** Перейти к Phase 4 (streaming draft, outbox с retry/`retry_after`,
   recovery после restart/sleep, laptop/systemd ops) по roadmap; отдельно закрыть pending Phase 3.3
   native Stop (`can_stop`/`stopped_message_generation`), когда API/клиент это подтвердит.
3. **[Issue #33] Image attachments.** Поддержка изображений в Telegram-промптах, когда задача
   будет приоритизирована (остаётся в backlog).
