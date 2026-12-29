# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.3 (2.3a–c) завершён; Phase 1 завершён (Gate G1 закрыт, live-run Phase 1.3 пройден);
ближайшие шаги (1–3):

1. **[Phase 2.4 / 3.1] Telegram output + permission confirmations.** Разбиение/форматирование
   сообщений > 4096 символов без разрыва code blocks, HTML/entities с plain fallback, документы
   для длинных diff/логов; permission confirmation UI с полной командой/`resources[0]`, Always
   показывает `save[0]`, `reject` очищает siblings, одноразовые TTL callbacks; обработчики
   событий `permission.*`/`form.*` вместо debug ignore. Готово, когда реальный permission flow
   проходит против mock OpenCode.
2. **[Production readiness] Real provider + units.** Заменить mock provider в
   `/etc/opencode/opencode.json` на реального доверенного провайдера/модель (baseline permissions
   без изменений); решить, включать ли `ghost-linkd.service` и `opencode.service` (сейчас disabled
   при загрузке); пересмотреть хранение/ротацию тестового бот-токена и credentials; повторить live
   smoke через Telegram с реальным провайдером. Готово, когда диалог с реальным провайдером
   работает, а секреты остаются root-only (секреты не печатать и не коммитить).
3. **[Phase 1.3 live redeploy] Deploy current main to target host.** Пересобрать/установить
   свежий `ghost-linkd`, вручную перезапустить disabled-at-boot units, проверить реальный Telegram
   `/new`, prompt, busy-кнопки Queue/Interrupt-and-send и `/cancel` с mock provider; проверить
   логи/БД/отсутствие дублей. Готово, когда live-flow проходит на текущем main (секреты не
   печатаются).
