# NEXT — GhostLink

Обновлено: 2026-12-29
Ближайшие шаги (1–3):

1. **[Phase 1.1] Cargo workspace + Rust CI.** Создать workspace крейтов по архитектуре (`core`, `tg`,
   `opencode`, `store`, `ghost-linkd`) на последнем стабильном Rust (1.101.0) и edition 2024 с
   последними совместимыми зависимостями (пин в `Cargo.lock`); CI: `fmt`, `clippy -D warnings`,
   `test`, `cargo deny`/`audit`, Cargo Dependabot; обновить обязательные проверки в ruleset.
   Готово, когда: workspace собирается, все проверки зелёные и добавлены в защиту `main`.
2. **[Phase 1.1] Fail-fast конфигурация + редактируемое логирование.** TOML-конфиг (числовой
   allowlist, список проектов, URL backend, таймауты), валидация при старте; `tracing` только
   идентификаторы/статусы, без текста сообщений и токенов; unit-тесты.
   Готово, когда: невалидный конфиг останавливает старт, тесты доказывают редактирование.
3. **[Phase 1.2] Agent sandbox + isolation-check.** Отдельные OS-пользователи, baseline permissions
   OpenCode 2.7.0 (`opencode_api`/`execute` deny, `external_directory` deny, без `--auto`), проверка
   эффективных политик через `/api/agent` и реальных вызовов инструментов (включая `execute` deny и
   shell-оговорку), worktree/snapshot rollback.
   Готово, когда: доказательства `isolation-check` записаны на тестовом хосте.
