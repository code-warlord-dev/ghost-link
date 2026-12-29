# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Bootstrap репозитория завершён; следующий — Phase 0 (Research and decisions).
Статус проекта: pre-alpha, кода демона ещё нет.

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
- D4 принят: язык реализации — Rust; зафиксирована политика свежести toolchain и зависимостей
  (ADR-0002): последний стабильный Rust (сейчас 1.101.0), edition 2024, последние совместимые
  версии зависимостей и инструментов; `rust-toolchain.toml` на канале `stable`; Markdown lint в CI
  на Node.js 26 LTS.

## Последний значимый шаг

- 2026-12-29 — принят D4 и политика toolchain/зависимостей (ADR-0002, Issue #3): Rust, последний
  стабильный Rust и edition 2024, свежие совместимые зависимости и инструменты,
  `rust-toolchain.toml`, CI на Node.js 26 LTS (см. `CHANGELOG.md`).

## Блокеры

- Нет.

## Открытые решения

- D1: готовый бот vs собственная реализация.
- D2: backend — OpenCode API напрямую vs Open WebUI.
- D3: транспорт — long polling vs webhook через Cloudflare.

D4 (язык реализации) принят: Rust, последний стабильный Rust и edition 2024 — см.
`docs/adr/0002-toolchain-and-dependency-policy.md`. D1–D3 ещё не приняты; рекомендации и контекст —
в `docs/roadmap.md` и `docs/adr/README.md`. До принятия ADR код, зависящий от открытых решений, не
пишем.
