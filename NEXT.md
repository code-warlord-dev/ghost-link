# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.3b завершён; ближайшие шаги (1–3); порядок отражает, что target-host проверка заблокирована
отсутствием root, поэтому кодовые шаги Phase 2 можно вести параллельно:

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
3. **[Target host Gate G1 / Phase 1.3]** Завершить target-host доказательства, `LoadCredential`
   для Telegram token + OpenCode password, live-проверка тестового бота, target-host read-тесты,
   rollback; записать доказательства. Готово, когда Gate G1/Phase 1 закрыты.
