# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.3b завершён; Gate G1 закрыт на целевом хосте (2026-12-29); ближайшие шаги (1–3);
Phase 1.3 live-запуск ждёт реальный тестовый токен, поэтому кодовые шаги Phase 2 можно вести
параллельно:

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
3. **[Phase 1.3] Live token + daemon start.** Заменить root-only placeholder
   `/etc/ghostlink/credentials/telegram_bot_token` на реальный тестовый токен бота (файл сейчас
   пустой/placeholder), прописать реальный numeric allowlist в `/etc/ghostlink/ghost-link.toml`,
   заменить mock provider в `/etc/opencode/opencode.json` на реальный доверенный провайдер
   (baseline permissions без изменений), пересобрать/установить текущий `ghost-linkd`, запустить
   `ghost-linkd.service` и `opencode.service`, проверить реальный Telegram flow, `LoadCredential=`
   и live isolation; готово, когда live-тест пройден (секреты не печатать и не коммитить).
