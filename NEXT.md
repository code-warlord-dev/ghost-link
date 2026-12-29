# NEXT — GhostLink

Обновлено: 2026-12-29
Ближайшие шаги (1–3); порядок отражает, что target-host проверка заблокирована отсутствием root,
поэтому кодовые шаги Phase 2 можно вести параллельно:

1. **[Phase 2.1b] SQLite inbox + single-instance lock + polling loop.** Реализовать в
   `ghost-link-store` rusqlite inbox (уникальный `update_id`, статусы
   `received`/`dispatching`/`done`, миграции) и single-instance lock; подключить в `ghost-linkd`
   polling loop: `deleteWebhook` на старте, `setMyCommands` с командами Phase 2.1,
   `allowed_updates` (`message`, `callback_query`, `stopped_message_generation`); порядок
   запись в inbox → сдвиг offset → dispatch, дубликаты игнорируются; allowlist/private-chat
   фильтр до парсинга команд; базовый dispatch и ответы на `/start`, `/help`, `/new`, `/status`.
   Готово, когда тесты доказывают: неизвестный пользователь получает тишину, повторный update с
   тем же `update_id` не создаёт повторный prompt, второй экземпляр демона отказывается
   запускаться, offset сохраняется только после записи в inbox, а демон проходит цикл против
   mock Bot API без реального токена.
2. **[Phase 2.2] OpenCode HTTP/SSE адаптер + contract tests.** Тонкий Rust-адаптер
   (`reqwest`/`serde`/SSE) по фикстурам Phase 0.2: Basic auth, JSON health `/api/info` с проверкой
   версии, идемпотентные client IDs для session/prompt, volatile SSE и reconcile по polling,
   маппинг permission/forms/interrupt.
   Готово, когда contract-тесты проходят на фикстурах и в адаптере нет автоматического replay
   prompt после сбоя.
3. **[Target host Gate G1 / Phase 1.3]** На целевом хосте с root/sudo и тестовым ботом:
   создать OS-пользователей `ghostlink`/`agent`, выдать ACL только на разрешённые проекты,
   установить systemd units, OpenCode baseline и credentials через `LoadCredential=`, выполнить
   target-host `isolation-check` (read-тесты без вывода секретов, `stat`/`namei`/`getfacl`,
   `/api/agent`, реальные tool calls, включая `execute` deny end-to-end), проверить
   worktree/snapshot rollback и доставку credentials; записать доказательства.
   Готово, когда доказательства Gate G1 записаны, Phase 1.3 проверена и Phase 1 закрыта.
