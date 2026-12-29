# NEXT — GhostLink

Обновлено: 2026-12-29
Ближайшие шаги (1–3):

1. **[Phase 0.2] Провести API spike на OpenCode 2.7.0.** Обновить локальный CLI OpenCode с 2.6.7 до
   2.7.0 и на тестовом репозитории и тестовом боте проверить: Basic auth и `GET /api/info` с
   JSON-валидацией; идемпотентность session/prompt по клиентским `id`, `delivery` (`steer`/`queue`)
   и `resume`; SSE `/api/event`, переподключение и experimental log; permissions
   `once`/`always`/`reject` и проверку обхода через `execute` (Code Mode) / `opencode_api`, а также
   явные `deny`/`ask` для `external_directory`; form; interrupt; рестарт сервера OpenCode и сверку
   состояния. Сохранить очищенные фикстуры в `docs/spikes/` и написать отчёт.
   Готово, когда: отчёт спайка и фикстуры закоммичены, реальный permission-запрос наблюдён и
   описан, результаты проверок permissions OpenCode 2.7.0 зафиксированы.
2. **[Gate G0 / ADR] Закрыть Gate G0 и обновить решения по результатам спайка.** Если находки
   меняют D1–D4 или baseline permissions, выпустить новый или обновлённый ADR и обновить
   `docs/security.md`, `docs/roadmap.md` и `STATE.md`; если изменений нет — зафиксировать закрытие
   Gate G0 и Phase 0.
   Готово, когда: Gate G0 закрыт с доказательствами (ADR, реальный permission-запрос, фикстуры с
   пином OpenCode 2.7.0), roadmap и state обновлены.
3. **[Phase 1.1] Заложить Cargo workspace и Rust CI.** Создать workspace на последнем стабильном
   Rust (1.101.0) и edition 2024 с последними совместимыми зависимостями (ADR-0002), крейты по
   `docs/architecture.md`; включить `fmt`, `clippy -D warnings`, `test`, `cargo deny` и Cargo
   Dependabot; обновить ruleset обязательных проверок.
   Готово, когда: workspace собирается, все проверки зелёные и добавлены в защиту `main`.
