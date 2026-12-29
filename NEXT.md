# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.3a завершён; ближайшие шаги (1–3); порядок отражает, что target-host проверка заблокирована
отсутствием root, поэтому кодовые шаги Phase 2 можно вести параллельно:

1. **[Phase 2.3b] Daemon wiring + SSE/reconcile + busy UX.** Загрузить пароль OpenCode из
   credentials/env, собрать `OpencodeClient`, `/new` создаёт сессию с клиентским ID, plain text
   отправляет prompt с клиентским `message` ID, один активный run на сессию, `/status` показывает
   backend/run; подписка на SSE с reconnect backoff+jitter и reconcile через `session_messages` /
   `active_sessions`, без авто-replay uncertain prompt; busy-session UX Queue / Interrupt-and-send
   (inline-кнопки/callbacks + pending actions с TTL и одноразовостью); заменить stub-ответы; тесты
   с loopback mock Telegram/OpenCode. Готово, когда allowlisted-пользователь получает реальные
   `/new` + prompt/answer через mock OpenCode, reconnect/restart не auto-replay-ит prompt, а
   stranger silence сохранён.
2. **[Phase 2.4 / 3.1] Telegram output + permission confirmations.** Разбиение сообщений > 4096
   символов, HTML/plain fallback, отправка файлов для длинного вывода, одноразовые TTL-кнопки
   подтверждения с показом полной команды и правила Always, reject очищает siblings. Готово,
   когда duplicate/expired callbacks отклоняются и реальный permission flow работает на mock
   backend.
3. **[Target host Gate G1 / Phase 1.3]** Проверка на целевом хосте с root и тестовым ботом:
   OS-пользователи `ghostlink`/`agent`, ACL только на разрешённые проекты, systemd units,
   credentials через `LoadCredential=` (Telegram token + OpenCode password), target-host
   read-тесты, rollback; записать доказательства. Готово, когда доказательства Gate G1 записаны,
   Phase 1.3 проверена и Phase 1 закрыта.
