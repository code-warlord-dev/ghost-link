# NEXT — GhostLink

Обновлено: 2026-12-29
Phase 2.1 завершён; ближайшие шаги (1–3); порядок отражает, что target-host проверка заблокирована
отсутствием root, поэтому кодовые шаги Phase 2 можно вести параллельно:

1. **[Phase 2.2] OpenCode HTTP/SSE adapter + contract tests.** Тонкий Rust-адаптер
   (`reqwest`/`serde`/SSE) по фикстурам Phase 0.2: Basic auth, JSON `/api/info` с проверкой
   версии, идемпотентные client IDs для session/prompt, `delivery`/`resume`, volatile SSE +
   reconcile через polling, permissions/forms/interrupt. Готово, когда contract-тесты проходят на
   фикстурах и нет автоматического replay prompt после сбоя.
2. **[Phase 2.3] Core run state machine + wire commands/prompts.** Заменить заглушки: `/new`
   создаёт OpenCode-сессию, `/status` показывает backend/run, plain text отправляет prompt (один
   активный run на сессию, queue/interrupt UX), семантика recovery. Готово, когда для
   allowlisted-пользователя `/new` + prompt + ответ работают против mock OpenCode без
   автоматического replay; тесты с fake backend.
3. **[Target host Gate G1 / Phase 1.3]** На целевом хосте с root/sudo и тестовым ботом: создать
   OS-пользователей `ghostlink`/`agent`, выдать ACL только на разрешённые проекты, установить
   systemd units, OpenCode baseline и credentials через `LoadCredential=` (токен и пароль
   OpenCode), выполнить target-host `isolation-check` (read-тесты без вывода секретов,
   `stat`/`namei`/`getfacl`, `/api/agent`, реальные tool calls, включая `execute` deny
   end-to-end), проверить worktree/snapshot rollback и доставку credentials; записать
   доказательства. Готово, когда доказательства Gate G1 записаны, Phase 1.3 проверена и Phase 1
   закрыта.
