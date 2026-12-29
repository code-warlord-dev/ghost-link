# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 1.1 завершён; следующий — Phase 1.2 (agent sandbox + isolation-check).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация и редактируемое логирование
готовы; runtime-цикл демона ещё не реализован; решения D1–D4 приняты.

## Сейчас

- Phase 1.1 завершён: Cargo workspace (`resolver = "3"`) с крейтами `ghost-link-core`,
  `ghost-link-tg`, `ghost-link-opencode`, `ghost-link-store` и бинарём `ghost-linkd`; edition 2024,
  последний стабильный Rust (1.101.0), `unsafe_code = "forbid"`. В CI job `Rust checks`:
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`,
  `cargo test --workspace --all-features --locked`, `cargo deny check` (cargo-deny 0.22.3).
- `Cargo.lock` закоммичен; `deny.toml` не менялся и проходит `cargo deny check`. В `ghost-linkd`
  добавлены последние совместимые зависимости: `clap` 4.6.10 (`derive`, `env`), `serde` 1.0.230
  (`derive`), `toml` 1.2.3, `thiserror` 2.0.27, `url` 2.5.9 (`serde`), `tracing` 0.1.45,
  `tracing-subscriber` 0.3.24 (`env-filter`, `fmt`), path-зависимость `ghost-link-core`, dev-зависимость
  `tempfile` 3.27.0. `ghost-link-core` остаётся без внешних зависимостей.
- Конфигурация (`crates/ghost-linkd/src/config.rs`): строгая TOML-схема с `deny_unknown_fields`;
  `telegram.allowed_user_ids` (непустой, уникальные, > 0), `opencode.url` (только `http`/`https`,
  loopback `localhost`/`127.0.0.0/8`/`::1`, без credentials/query/fragment/пути, нормализуется с
  путём `/`), `projects` (непустой map имён 1–64 символов без пробелов и control-символов на
  абсолютные существующие каталоги, не файлы и не `/`), опциональные `timeouts` (по умолчанию
  15/300/300 секунд, каждое значение > 0). `ConfigError` (thiserror) не раскрывает URL с
  credentials, пути проектов, ID allowlist и содержимое конфига; `Config::load` добавляет путь
  файла, `Config::from_toml_str` доступен для тестов.
- CLI (`crates/ghost-linkd/src/main.rs`): `clap` с `--config <PATH>` (fallback `GHOSTLINK_CONFIG`) и
  `--check-config`; при ошибке конфигурации логирует безопасное сообщение и завершается с ненулевым
  кодом; при успехе логирует сводку и явно сообщает, что runtime-цикл не реализован (Phase 2+).
- Логирование (`crates/ghost-linkd/src/logging.rs`): `tracing-subscriber` пишет в `stderr` с
  отключёнными ANSI, фильтр из `RUST_LOG` при валидном значении иначе `info`; `log_loaded_config`
  выводит только количества allowlist/проектов, host/port backend и таймауты — без ID, путей,
  полного URL, секретов и текста сообщений.
- `Redacted<T>` (`crates/ghost-link-core/src/redact.rs`, реэкспорт из `lib.rs`): `Debug`/`Display`
  всегда печатают `[REDACTED]`, доступ к значению только через `expose_secret()`, без `Serialize`
  и без внешних зависимостей `ghost-link-core`.
- Тесты: 37 (29 unit в `ghost-linkd` для конфигурации и логирования, 4 CLI integration в
  `crates/ghost-linkd/tests/cli.rs`, 3 unit + 1 doctest в `ghost-link-core`); покрывают defaults,
  unknown/missing поля, allowlist, loopback/не-loopback URL, редактирование credentials, проекты,
  таймауты, `Redacted<T>` и отсутствие утечек в логах.
- Пример конфигурации `config/ghost-link.example.toml` (только плейсхолдеры) и документация
  `docs/configuration.md`; обновлены `README.md`, `docs/README.md`, `docs/secrets.md`,
  `docs/roadmap.md`, `.env.example`, `scripts/check-repo.sh`, `STATE.md`, `NEXT.md`, `CHANGELOG.md`.
- Live-ruleset `Protect main` (ID `30784027`) без bypass, strict; 5 обязательных контекстов:
  `Repository hygiene`, `Markdown lint`, `Secret scan`, `PR title`, `Rust checks`. Phase 0 закрыт
  (Gate G0): API spike OpenCode 2.7.0 и 36 санитизированных фикстур в
  `docs/spikes/2026-12-29-opencode-v2.7.0-api/`.

## Последний значимый шаг

- 2026-12-29 — Phase 1.1 завершён: fail-fast TOML-конфигурация, CLI `--check-config`, `Redacted<T>`,
  редактируемое `tracing`-логирование, тесты и документация
  ([Issue #11](https://github.com/code-warlord-dev/ghost-link/issues/11),
  [PR #12](https://github.com/code-warlord-dev/ghost-link/pull/12)); обновлены roadmap, README,
  docs/secrets, STATE, NEXT и CHANGELOG.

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
