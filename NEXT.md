# NEXT — GhostLink

Обновлено: 2026-12-29
Ближайшие шаги (1–3):

1. **[Phase 1.2] Agent sandbox + isolation-check.** Отдельные OS-пользователи, baseline permissions
   OpenCode 2.7.0 (`opencode_api`/`execute` deny, `external_directory` deny, без `--auto`), проверка
   эффективных политик через `/api/agent` и реальных вызовов инструментов (включая `execute` deny
   end-to-end и shell-оговорку `external_directory`), worktree/snapshot rollback.
   Готово, когда: доказательства `isolation-check` записаны на тестовом хосте.
2. **[Phase 1.3] Бот + доставка секретов.** Тестовый бот (нельзя добавить в группы), числовой
   allowlist владельца, systemd `LoadCredential=` для токена и пароля OpenCode, проверка, что агент
   не может прочитать секреты; критерии Gate G1 (isolation).
   Готово, когда: секреты доставляются через `LoadCredential=`, агент не может их прочитать и
   подтверждены критерии Gate G1.
3. **[Phase 2.1] Telegram long-polling адаптер + идемпотентность inbox.** `getUpdates`,
   `deleteWebhook`, `allowed_updates`, фильтр allowlist/личных чатов до парсинга команд,
   уникальный `update_id`, подтверждение offset только после записи в inbox, строго один экземпляр
   демона.
   Готово, когда: повторный update с тем же `update_id` не создаёт повторный prompt, а второй
   экземпляр демона не запускается.
