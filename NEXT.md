# NEXT — GhostLink

Обновлено: 2026-12-29
Ближайшие шаги (1–3):

1. **[Phase 1.1] Fail-fast конфигурация + редактируемое логирование.** TOML-конфиг (числовой
   allowlist, список проектов, URL backend, таймауты), валидация при старте; `tracing` только
   идентификаторы/статусы, без текста сообщений и токенов; unit-тесты.
   Готово, когда: невалидный конфиг останавливает старт, тесты доказывают редактирование секретов
   и отсутствие текста сообщений в логах.
2. **[Phase 1.2] Agent sandbox + isolation-check.** Отдельные OS-пользователи, baseline permissions
   OpenCode 2.7.0 (`opencode_api`/`execute` deny, `external_directory` deny, без `--auto`), проверка
   эффективных политик через `/api/agent` и реальных вызовов инструментов (включая `execute` deny
   end-to-end и shell-оговорку `external_directory`), worktree/snapshot rollback.
   Готово, когда: доказательства `isolation-check` записаны на тестовом хосте, включая `execute`
   deny end-to-end.
3. **[Phase 2.1] Telegram long-polling адаптер + идемпотентность inbox.** `getUpdates`-цикл,
   `deleteWebhook` на старте, `allowed_updates`, фильтр `from.id` и личных чатов до парсинга команд,
   уникальный `update_id`, подтверждение offset только после записи в inbox, строго один экземпляр
   демона.
   Готово, когда: повторный update с тем же `update_id` не создаёт повторный prompt, offset не
   подтверждается до записи в inbox, второй экземпляр демона не запускается.
