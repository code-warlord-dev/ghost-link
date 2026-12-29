# NEXT — GhostLink

Обновлено: 2026-12-29
Ближайшие шаги (1–3); порядок отражает, что target-host проверка заблокирована отсутствием root,
поэтому кодовые шаги Phase 2 можно вести параллельно:

1. **[Phase 2.1] Telegram long-polling адаптер + inbox idempotency.** Реализовать long polling:
   `getUpdates`, `deleteWebhook`, `allowed_updates`, строго один экземпляр демона; фильтр allowlist
   по числовому `from.id` и только личные чаты до парсинга команд; уникальный `update_id`,
   подтверждение offset только после записи в inbox; дубликаты игнорируются.
   Готово, когда тесты доказывают: неизвестный пользователь получает тишину, повторный update с тем
   же `update_id` не создаёт повторный prompt, второй экземпляр демона не запускается.
2. **[Phase 2.2] OpenCode HTTP/SSE адаптер + contract tests.** Тонкий Rust-адаптер
   (`reqwest`/`serde`/SSE) по фикстурам Phase 0.2: Basic auth, JSON health `/api/info` с проверкой
   версии, идемпотентные client IDs для session/prompt, volatile SSE и reconcile по polling,
   маппинг permission/forms/interrupt.
   Готово, когда contract-тесты проходят на фикстурах и в адаптере нет автоматического replay
   prompt после сбоя.
3. **[Phase 1.2/1.3 target host + Gate G1]** На целевом хосте с root/sudo и тестовым ботом:
   создать OS-пользователей `ghostlink`/`agent`, выдать ACL только на разрешённые проекты,
   установить systemd units, OpenCode baseline и credentials через `LoadCredential=`, выполнить
   target-host `isolation-check` (read-тесты без вывода секретов, `stat`/`namei`/`getfacl`,
   `/api/agent`, реальные tool calls, включая `execute` deny end-to-end), проверить
   worktree/snapshot rollback и записать доказательства.
   Готово, когда доказательства Gate G1 записаны и Phase 1 закрыта.
