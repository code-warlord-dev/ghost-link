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

## Последний значимый шаг

- 2026-12-29 — repository bootstrap: репозиторий, защита веток, CI, документы, шаблоны и
  агентские инструкции (см. `CHANGELOG.md`).

## Блокеры

- Нет.

## Открытые решения

- D1: готовый бот vs собственная реализация.
- D2: backend — OpenCode API напрямую vs Open WebUI.
- D3: транспорт — long polling vs webhook через Cloudflare.
- D4: язык реализации — Rust vs TypeScript vs C#.

Все четыре решения ещё не приняты; рекомендации и контекст — в `docs/roadmap.md` и
`docs/adr/README.md`. До принятия ADR код, зависящий от этих решений, не пишем.
