# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 1.1 — Cargo workspace + Rust CI завершён; следующий — конфиг и логирование.
Статус проекта: pre-alpha; скелет Cargo workspace существует, функциональности демона ещё нет; решения D1–D4 приняты.

## Сейчас

- Phase 1.1 (workspace + Rust CI): в корне создан Cargo workspace (`resolver = "3"`) с крейтами
  `ghost-link-core`, `ghost-link-tg`, `ghost-link-opencode`, `ghost-link-store` и бинарём
  `ghost-linkd`; edition 2024, последний стабильный Rust (1.101.0), `unsafe_code = "forbid"`,
  внешних зависимостей пока нет.
- `Cargo.lock` закоммичен; `deny.toml` настроен под cargo-deny 0.22.3 (advisories, bans, allowlist
  лицензий, только crates.io); `rust-toolchain.toml` выбирает `stable` с `rustfmt` и `clippy`.
- В CI добавлен job `rust` с именем проверки `Rust checks`: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`,
  `cargo test --workspace --all-features --locked`, `cargo deny check`; cargo-deny 0.22.3 ставится
  через `taiki-e/install-action`, закреплённый по полному SHA.
- Включён Cargo Dependabot: еженедельно (понедельник 06:00 UTC), сгруппированные обновления,
  метка `dependencies`, префикс коммита `build(deps)`.
- `Rust checks` добавлена в `.github/rulesets/main.json` и применена в live-ruleset `Protect main`
  (ID `30784027`): 5 обязательных контекстов, strict, без bypass.
- Ветка `main` защищена ruleset без bypass; сейчас обязательны проверки: `Repository hygiene`,
  `Markdown lint`, `Secret scan`, `PR title`, `Rust checks`.
- Phase 0 закрыт (Gate G0): API spike OpenCode 2.7.0, 36 санитизированных фикстур и baseline
  permissions — `docs/spikes/2026-12-29-opencode-v2.7.0-api/`.

## Последний значимый шаг

- 2026-12-29 — Phase 1.1: Cargo workspace и Rust CI (Issue #9,
  [PR #10](https://github.com/code-warlord-dev/ghost-link/pull/10)); добавлены скелеты пяти крейтов,
  `Cargo.lock`, `deny.toml`, job `Rust checks`, Cargo Dependabot; live-ruleset `Protect main`
  (ID `30784027`) обновлён и применён: 5 обязательных контекстов, strict, без bypass; обновлены
  architecture, roadmap, repository settings, README, CONTRIBUTING, skills, STATE, NEXT и CHANGELOG.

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
