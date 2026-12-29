# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 2.1a завершён (Telegram adapter + ingress filter); далее 2.1b (SQLite inbox + poller).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое логирование,
deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap, pure ingress
filter/парсинг команд и тонкий token-safe Telegram Bot API клиент готовы; runtime-цикл демона,
SQLite inbox и single-instance lock ещё не реализованы; решения D1–D4 приняты.

## Сейчас

- Phase 2.1a завершён (2026-12-29):
  - `ghost-link-core::ingress` — pure-модуль без I/O и внешних зависимостей: `ChatKind`,
    `MessageUpdate`, `RejectReason`, `AcceptedUpdate`, `Admission`, `admit_update` и строгий
    `parse_command` для `/start`, `/help`, `/new`, `/status` (опциональный `@botname`, окружающие
    пробелы; аргументы, верхний регистр и неизвестные команды отклоняются), плюс
    `AcceptedUpdate::command()`. Порядок допуска: `from_id` → `MissingSender`/`NotAllowlisted`,
    затем `ChatKind::Private` → `NotPrivateChat`; reject reason не хранит текст сообщения, а
    `Debug` для `MessageUpdate`/`AcceptedUpdate` редактирует `text`.
  - `ghost-link-tg` — тонкий async Bot API клиент: `TelegramClient::new`/`with_base_url`
    (HTTPS или loopback HTTP, только корневой путь, без credentials/query/fragment; редиректы
    отключены), `delete_webhook`, `set_my_commands`
    (`BotCommand::default_commands` для `start`/`help`/`new`/`status`), `get_updates`
    (JSON `timeout`, `allowed_updates`, `offset` только при `Some`; HTTP-таймаут
    `timeout + 10s`; `Update::Message` и `Update::Unsupported`), `send_message`.
    `TelegramError::Api` сохраняет `error_code`/`description`/`retry_after`; транспортные и
    non-JSON ошибки санитизированы (`without_url` + скруббинг токена), `Debug` клиента
    редактирует токен; `Debug`/`Display` ошибок не содержат токен или полный URL.
  - Зависимости (последние совместимые, ADR-0002): `reqwest` 0.13.5 без default features с
    `json` + `rustls` (aws-lc-rs, без OpenSSL), `serde` 1.0.230 (derive), `serde_json` 1.0.157,
    `thiserror` 2.0.27, `url` 2.5.9 и path-зависимость `ghost-link-core`; dev-зависимость
    `tokio` 1.55.1 (`macros`, `rt-multi-thread`, `net`, `io-util`, `time`) для локального mock
    HTTP-сервера. В `deny.toml` в allowlist лицензий добавлена только `CDLA-Permissive-2.0`
    (данные корневых сертификатов Mozilla в `webpki-root-certs`, транзитивно через
    `rustls-platform-verifier`); advisories/bans/sources не ослаблялись.
  - Тесты: `ghost-link-core` — 17 unit (14 новых ingress + 3 `Redacted`) и 1 doctest;
    `ghost-link-tg` — 12 integration-тестов на локальном `tokio::net::TcpListener`
    mock-сервере (payloads, wire JSON, malformed update, API errors/429, non-JSON, connection
    drop, saturating timeout, base URL validation, token redaction). Реальные сетевые вызовы
    Telegram не выполнялись.
  - Вне рамок 2.1a (Phase 2.1b): SQLite inbox, single-instance lock, polling loop, порядок
    inbox write → offset advance → dispatch, command dispatch/replies и подключение к
    `ghost-linkd`; runtime-цикл демона по-прежнему отсутствует.
- Phase 1.1 завершён: Cargo workspace (`resolver = "3"`) с крейтами `ghost-link-core`,
  `ghost-link-tg`, `ghost-link-opencode`, `ghost-link-store` и бинарём `ghost-linkd`; edition 2024,
  последний стабильный Rust (1.101.0), `unsafe_code = "forbid"`. В CI job `Rust checks`:
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`,
  `cargo test --workspace --all-features --locked`, `cargo deny check` (cargo-deny 0.22.3).
- Конфигурация (`crates/ghost-linkd/src/config.rs`), CLI (`--config`, `--check-config`), логирование
  (`tracing`, `RUST_LOG`, безопасная сводка), `Redacted<T>` — без изменений в Phase 2.1a; 37 тестов
  Phase 1.1 остаются в силе. Всего в workspace 63 теста: core 17 unit + 1 doctest, tg 12
  integration, ghost-linkd 29 unit + 4 integration.
- Phase 1.2 (dev-часть) завершена:
  - `deploy/opencode/opencode.json` — production baseline permissions OpenCode 2.7.0 без секретов и
    provider-настроек: `read *` allow, `read *.env` deny, `read *.env.*` deny, `edit *` ask,
    `shell *` ask, `shell git status *` allow, `shell git push *` deny, `external_directory` deny,
    `opencode_api` deny, `execute` deny.
  - `deploy/systemd/ghost-linkd.service` — unit-шаблон демона: `User/Group=ghostlink`,
    `ExecStart=/usr/local/bin/ghost-linkd --config /etc/ghostlink/ghost-link.toml`,
    `Restart=on-failure`, `StateDirectory=ghostlink`, `StateDirectoryMode=0700`, `UMask=0077`,
    `LoadCredential=` для `telegram_bot_token` и `opencode_password` (пути
    `/etc/ghostlink/credentials/...`; runtime пока не читает credentials — Phase 1.3), hardening
    (`NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=strict`, `ProtectHome`,
    kernel/cgroup protections, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`,
    `RestrictSUIDSGID`, `LockPersonality`, пустые capabilities).
  - `deploy/systemd/opencode.service` — unit-шаблон агента: `User/Group=agent`,
    `WorkingDirectory=/var/lib/opencode`, `StateDirectory=opencode` (0700), изолированные
    HOME/XDG (`HOME=/var/lib/opencode`, `XDG_CONFIG_HOME=/etc/opencode` и др.),
    `ExecStart=/bin/sh -c '... exec /usr/local/bin/opencode serve --hostname 127.0.0.1 --port 4096'`
    без `--auto`, пароль через `LoadCredential=opencode_password:/etc/opencode/credentials/opencode_password`
    в `OPENCODE_PASSWORD` (экранирование `$$`, `set -eu`, без command injection), hardening
    (`NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=full`,
    `InaccessiblePaths=/etc/ghostlink /var/lib/ghostlink`, kernel/cgroup protections,
    `RestrictAddressFamilies`, `RestrictSUIDSGID`, `LockPersonality`, пустые capabilities; без
    `ProtectHome`, чтобы проекты в `/home` оставались доступны по ACL).
  - `scripts/isolation-check.sh` — root-free bubblewrap smoke test (dev-only): создаёт временные
    каталоги через `mktemp -d`, монтирует только разрешённый проект `/mnt/project` и синтетический
    agent-home `/mnt/agent-home`, скрывает `/home`, `/root`, `/tmp`, `/var`, `/opt`, `/srv`; 9/9
    проверок PASS локально (identity 65534 ≠ host UID, чтение/запись проекта, agent-home, скрытые
    fake credentials/sibling/host home/host scratch, read-only `/etc` и `/usr`).
  - `docs/isolation.md` — production-модель изоляции (OS-пользователи, раскладка ФС и права,
    systemd units, ACL, provisioning-команды для root, target-host процедура проверки, Gate G1).
  - `docs/isolation/2026-12-29-bubblewrap-sandbox.md` — отчёт о dev-проверке: 9/9 bubblewrap
    проверок и 15/15 live-проверок OpenCode 2.7.0 в bubblewrap с mock provider (порты
    14098/14099, test-only пароль, без реальных секретов/проектов). Подтверждены: `/api/info`
    (401 без/с неверным auth, 200 JSON v2.7.0), эффективная политика `build` через
    `/api/agent?location[directory]=...` (baseline-блок из 10 правил добавляется после встроенных;
    last-match), `shell` ask с полной командой в `resources[0]` и `save`, `git status` allow,
    `git push` deny без запроса, `.env` и `.env.local` read deny без утечки содержимого, README
    allow, `external_directory` deny, одобренный `shell cat` скрытого daemon-credential падает
    внутри bwrap (файл отсутствует), `edit` ask до изменения файла, `execute` deny end-to-end
    (инструмент не рекламируется модели, принудительный вызов → `No tool named "execute" is
    currently available`, без permission-запроса), `opencode_api` deny (в scratch-сессии с
    временным `execute` allow: `Permission denied: opencode_api`), сохранённых правил нет.
  - `docs/security.md` — в baseline добавлен `*.env.*` deny и ссылки на dev-проверку;
    `docs/secrets.md` — пути credential-файлов приведены к `credentials/`; обновлены
    `docs/roadmap.md`, `README.md`, `docs/README.md`, `CONTRIBUTING.md`, `scripts/check-repo.sh`.
- Ограничения Phase 1.2: на dev-хосте нет root/passwordless sudo; настоящие OS-пользователи
  `ghostlink`/`agent`, ACL, запуск systemd units, `LoadCredential=` и target-host read-тесты не
  проверены. Bubblewrap в dev-режиме маппит host UID в 65534 в user namespace на том же ядре — это
  mount/user-namespace изоляция, а не отдельные реальные OS-аккаунты.
- Проверки Phase 1.2: `./scripts/isolation-check.sh` — 9/9 PASS; live OpenCode harness — 15/15 PASS;
  `systemd-analyze verify deploy/systemd/opencode.service` — exit 0;
  `systemd-analyze verify deploy/systemd/ghost-linkd.service` — только ожидаемое предупреждение об
  отсутствующем `/usr/local/bin/ghost-linkd` (синтаксис OK); shell-фрагмент `ExecStart` проверен
  отдельно (пароль экспортируется, отсутствие credential → exit 1).
- Проверки Phase 2.1a: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked -- -D warnings`, `cargo test --workspace --all-features --locked`,
  `cargo deny check` (cargo-deny 0.22.3), `./scripts/check-repo.sh`,
  `python3 scripts/check-config.py`, markdownlint (Node 26) и gitleaks — см. PR CI.

## Последний значимый шаг

- 2026-12-29 — Phase 2.1a: добавлены pure ingress admission и парсинг команд в `ghost-link-core`,
  тонкий token-safe Telegram Bot API клиент в `ghost-link-tg` с mock-тестами; обновлены
  roadmap/README/state/NEXT/CHANGELOG и `deny.toml` (`CDLA-Permissive-2.0` для
  `webpki-root-certs`); runtime loop/inbox не подключены
  ([Issue #15](https://github.com/code-warlord-dev/ghost-link/issues/15),
  [PR #16](https://github.com/code-warlord-dev/ghost-link/pull/16)); Gate G1 остаётся открыт до
  проверки на целевом хосте.

## Блокеры

- Gate G1 требует целевой хост с root/sudo: создать `ghostlink`/`agent`, выдать ACL только на
  разрешённые проекты, установить и запустить systemd units, проверить `LoadCredential=` и
  target-host read-тесты (см. `docs/isolation.md`).
- Phase 1.3 требует тестовый Telegram-бот токен и реальные/тестовые credentials на целевом хосте
  для проверки доставки через `LoadCredential=`; без них кодовые шаги Phase 2.1b/2.2 можно вести
  независимо (Phase 2.1b — против mock Bot API).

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
