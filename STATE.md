# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 0.2 — API spike OpenCode v2.7.0.
Статус проекта: pre-alpha, кода демона ещё нет; решения D1–D4 приняты.

## Сейчас

- Публичный репозиторий `code-warlord-dev/ghost-link` создан; `main` защищён ruleset без bypass,
  теги `v*` защищены от удаления и перезаписи.
- Базовый CI включает четыре обязательные проверки: `Repository hygiene`, `Markdown lint`,
  `Secret scan`, `PR title`.
- Включены secret scanning, push protection, private vulnerability reporting, Dependabot alerts и
  security updates; ветка `main` принимает изменения только через PR и squash merge.
- Подготовлены английские публичные документы, шаблоны Issue/PR, бейджи, логотип, ADR-0001 и
  агентское рабочее пространство с семью скиллами.
- Начальный bootstrap-коммит был отправлен в `main` до включения защиты — это единственное
  исключение; все последующие изменения только через ветки и PR.
- Защита `main`, все четыре обязательные проверки и squash-only merge проверены end-to-end через
  документационный PR; CI зелёный.
- D4 принят: язык реализации — Rust; политика свежести toolchain и зависимостей (ADR-0002):
  последний стабильный Rust (1.101.0), edition 2024, последние совместимые версии зависимостей и
  инструментов; `rust-toolchain.toml` на канале `stable`; Markdown lint в CI на Node.js 26 LTS.
- D1–D3 приняты (ADR-0003–ADR-0005):
  - D1 — собственный Rust-демон `ghost-linkd`, без adopt/fork; у существующих ботов заимствуем
    только идеи UX/дизайна, не код ([ADR-0003](docs/adr/0003-build-custom-rust-daemon.md)).
  - D2 — прямой backend OpenCode V2 HTTP API, Open WebUI исключён; OpenCode 2.7.0 закреплён для
    Phase 0.2–1.x, тонкий собственный Rust-адаптер (HTTP + SSE); ACP — только документированный
    fallback, не выбранный путь ([ADR-0004](docs/adr/0004-direct-opencode-api-backend.md)).
  - D3 — транспорт Telegram: outbound-only long polling; Cloudflare Tunnel/Worker вне пути
    сообщений; опциональный внешний heartbeat Worker остаётся Phase 5 для offline-алертов
    ([ADR-0005](docs/adr/0005-telegram-long-polling-transport.md)).
- Запланирован Phase 0.2 API spike на OpenCode 2.7.0; локальный CLI OpenCode 2.6.7 нужно обновить
  до 2.7.0 перед спайком.

## Последний значимый шаг

- 2026-12-29 — приняты D1–D3 и записаны как ADR-0003, ADR-0004 и ADR-0005 (Issue #5): собственный
  Rust-демон, прямой OpenCode V2 HTTP API с пином 2.7.0, outbound-only long polling. Обновлены
  индекс ADR, архитектура, security (предупреждение о проверке permissions в OpenCode 2.7.0),
  roadmap, contributing, README, STATE/NEXT и CHANGELOG.

## Блокеры

- Нет. Для Phase 0.2 нужны тестовое окружение и тестовый бот (без production-секретов); локальный
  CLI OpenCode 2.6.7 требует обновления до 2.7.0.

## Открытые решения

- Нет (D1–D4 приняты).
- Принятые решения:
  - D1 — собственный Rust-демон `ghost-linkd`, без adopt/fork
    ([ADR-0003](docs/adr/0003-build-custom-rust-daemon.md)).
  - D2 — прямой OpenCode V2 HTTP API (пин 2.7.0), Open WebUI исключён
    ([ADR-0004](docs/adr/0004-direct-opencode-api-backend.md)).
  - D3 — outbound-only long polling для Telegram
    ([ADR-0005](docs/adr/0005-telegram-long-polling-transport.md)).
  - D4 — Rust, последний стабильный Rust (1.101.0), edition 2024
    ([ADR-0002](docs/adr/0002-toolchain-and-dependency-policy.md)).
