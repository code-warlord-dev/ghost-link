# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 1 завершён (Gate G1 закрыт; Phase 1.3 live-run с реальным тестовым токеном и mock OpenCode
пройден); Phase 2.3b завершён; ближайшие шаги (1–3):

1. **[Phase 2.3c] Busy UX + callback routing + `/cancel`.** Inline-кнопки Queue /
   Interrupt-and-send вместо busy-текста; `callback_query` в ingress/admission; одноразовые
   pending actions с TTL (короткий ключ, привязка к `from.id`/chat/session, атомарное
   потребление); `/cancel` через OpenCode interrupt; тесты на чужого пользователя, истёкший ключ,
   двойной клик и один активный run. Готово, когда queue/interrupt UX работает против mock
   Telegram/OpenCode.
2. **[Phase 2.4 / 3.1] Telegram output + permission confirmations.** Разбиение/форматирование
   сообщений > 4096 символов с plain fallback, документы для длинных diff/логов, подтверждения
   permissions с полной командой/`resources[0]`, Always показывает `save[0]`, reject очищает
   siblings, одноразовые TTL callback. Готово, когда реальный permission flow проходит против mock
   OpenCode.
3. **[Production readiness] Real provider + units.** Заменить mock provider в
   `/etc/opencode/opencode.json` на реальный доверенный провайдер/модель (baseline permissions без
   изменений); решить, включать ли `ghost-linkd.service` и `opencode.service` (сейчас disabled при
   загрузке); пересмотреть хранение/ротацию тестового бот-токена и credentials; повторить live
   smoke через Telegram с реальным провайдером. Готово, когда диалог с реальным провайдером
   работает, а секреты остаются root-only (секреты не печатать и не коммитить, не попадать в
   docs/логи).
