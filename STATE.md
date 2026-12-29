# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 0 завершён (Gate G0 закрыт); следующий — Phase 1.1: Cargo workspace + Rust CI.
Статус проекта: pre-alpha, кода демона ещё нет; решения D1–D4 приняты.

## Сейчас

- Phase 0.2 API spike выполнен на изолированном официальном OpenCode 2.7.0 (Linux x64, SHA256
  `da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60`): временные XDG-каталоги,
  `env -i`, порты `127.0.0.1:14096` (OpenCode) и `127.0.0.1:14097` (локальный mock-провайдер), без
  реальных секретов, проектов и вызовов Telegram. Существующий рабочий CLI 2.6.7 и его state не
  изменялись — использовался отдельный бинарник 2.7.0.
- Подтверждено live: health требует JSON + `version` (старые V1-пути отдают HTML 200);
  идемпотентность `POST /api/session` и prompt по клиентским `id` (конфликт 409), `resume:false`
  только ставит в очередь, `steer`/`queue`; SSE `/api/event` волатилен и не replay'ит пропущенное
  (heartbeat ~15 с), experimental log на дефолтном `serve` отдаёт только `log.synced`
  (`events.persist=false`); permissions `once`/`always`/`reject` (включая отмену всех pending в
  сессии при `reject`); `opencode_api` allow/ask/deny и запрет self-approval через `opencode://`
  (POST permission reply и PATCH session permissions заблокированы); `external_directory`
  срабатывает для файловых инструментов, но не для shell `cat` вне репозитория; формы
  (`question`), interrupt; foreground `opencode serve` не возобновляет run после SIGKILL.
- Gate G0 закрыт; baseline permissions в `docs/security.md` обновлён (`opencode_api` и `execute`
  в `deny`, пометки про `external_directory`, `reject`, `resources[0]`/`save[0]`), обновлены
  architecture, ADR-0004 (addendum), roadmap, README, CHANGELOG и NEXT.
- Публичный отчёт и 36 санитизированных фикстур:
  `docs/spikes/2026-12-29-opencode-v2.7.0-api/`.
- Ветка `main` защищена ruleset без bypass; обязательные проверки: `Repository hygiene`,
  `Markdown lint`, `Secret scan`, `PR title`.

## Последний значимый шаг

- 2026-12-29 — Phase 0.2 spike опубликован (Issue #7,
  [PR #8](https://github.com/code-warlord-dev/ghost-link/pull/8), отчёт
  `docs/spikes/2026-12-29-opencode-v2.7.0-api/README.md`), Gate G0 и Phase 0 закрыты; обновлены
  security/architecture/ADR-0004/roadmap/README/STATE/NEXT/CHANGELOG.

## Блокеры

- Нет.

## Открытые решения

- Нет (D1–D4 приняты):
  - D1 — собственный Rust-демон `ghost-linkd`, без adopt/fork
    ([ADR-0003](docs/adr/0003-build-custom-rust-daemon.md)).
  - D2 — прямой OpenCode V2 HTTP API (пин 2.7.0), Open WebUI исключён
    ([ADR-0004](docs/adr/0004-direct-opencode-api-backend.md)).
  - D3 — outbound-only long polling для Telegram
    ([ADR-0005](docs/adr/0005-telegram-long-polling-transport.md)).
  - D4 — Rust, последний стабильный Rust (1.101.0), edition 2024
    ([ADR-0002](docs/adr/0002-toolchain-and-dependency-policy.md)).
