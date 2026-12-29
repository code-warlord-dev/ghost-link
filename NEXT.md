# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.2 завершён; ближайшие шаги (1–3); порядок отражает, что target-host проверка заблокирована
отсутствием root, поэтому кодовые шаги Phase 2 можно вести параллельно:

1. **[Phase 2.3] Core run state machine + wire `/new`, `/status`, prompts to OpenCode.** Заменить
   stub-ответы: typed client IDs, один активный run на сессию, Queue / Interrupt-and-send UX, SSE
   subscription с reconnect backoff/jitter и reconcile через read APIs (без авто-replay), маппинг
   permission requests/forms/interrupt в pending actions; тесты с fake backend и loopback mock
   OpenCode/Telegram. Готово, когда allowlisted-пользователь получает реальные `/new` +
   prompt/answer через mock OpenCode, restart/reconnect не auto-replay-ит prompt, а stranger
   silence сохранён.
2. **[Phase 2.4 / 3.1] Telegram output + one-time TTL confirmations.** 4096-char splitting без
   поломки code blocks, HTML/plain fallback, files/documents для длинных diff/log, permission
   confirmation UI (полная команда/`resources[0]`, Always показывает `save[0]`, одноразовые
   callback с TTL и проверкой `from.id`, reject очищает siblings). Готово, когда
   duplicate/expired callbacks отклоняются и реальный permission flow работает.
3. **[Target host Gate G1 / Phase 1.3]** Проверка на целевом хосте с root и тестовым ботом:
   OS-пользователи `ghostlink`/`agent`, ACL только на разрешённые проекты, systemd units,
   credentials через `LoadCredential=` (Telegram token + OpenCode password), target-host
   read-тесты, worktree/snapshot rollback и доставка credentials; записать доказательства. Готово,
   когда доказательства Gate G1 записаны, Phase 1.3 проверена и Phase 1 закрыта.
