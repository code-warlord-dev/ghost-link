# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 2.1 завершён; следующий — Phase 2.2 (OpenCode HTTP/SSE adapter).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое логирование,
deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap, pure ingress
filter/парсинг команд, token-safe Telegram Bot API клиент, SQLite inbox с миграциями,
single-instance lock, загрузка Telegram-токена и long-polling runtime с базовыми stub-ответами
готовы; OpenCode-адаптер ещё не подключён, Gate G1/Phase 1.3 ждут целевой хост; решения D1–D4
приняты.

## Сейчас

- Phase 2.1b завершён (2026-12-29):
  - `ghost-link-store` — SQLite inbox на `rusqlite` 0.44.0 (`bundled`, без `unsafe` в крейте):
    `Store::open`/`open_in_memory`, `PRAGMA user_version = 1` с миграцией схемы (версия новее
    поддерживаемой отклоняется), `busy_timeout` 5 c, `foreign_keys=ON`; таблица `inbox`
    (`update_id` PRIMARY KEY, `from_id`, `chat_id`, `message_text`, `message_date`, `status`
    CHECK `received`/`dispatching`/`done`, `received_at`, `updated_at`). `insert_received`
    (`INSERT OR IGNORE`) возвращает `true` только для новой строки и не меняет существующую,
    переходы строгие `received -> dispatching -> done`, есть `get`/`list_all`; файл БД на Unix
    принудительно `0600`; `Debug` для `InboxEntry`/`NewInboxEntry` редактирует текст; конструктор
    `NewInboxEntry::from_accepted`. Автоповтор/диспетчеризация из Store на старте не реализованы.
  - `ghost-linkd` state dir/lock/credentials:
    - `--state-dir <PATH>` (env `GHOSTLINK_STATE_DIR`); fallback: первый непустой элемент
      `STATE_DIRECTORY` (systemd `StateDirectory=ghostlink`, двоеточия), затем
      `XDG_STATE_HOME/ghost-link`, затем `$HOME/.local/state/ghost-link`; каталог создаётся и
      принудительно `0700` на Unix; внутри `ghost-link.db` и `ghost-link.lock`.
    - `InstanceLock` на `fs4` 1.1.1 (`flock` через `rustix`): `AlreadyRunning` отдельно от I/O
      ошибок, lock-файл `0600`, пишет PID и `started_at`, снимается при drop, файл не удаляется
      (нет inode-race); независимый второй open в том же процессе конфликтует.
    - `credentials`: Telegram-токен читается из `$CREDENTIALS_DIRECTORY/telegram_bot_token`
      (приоритет managed-окружения), иначе из `TELEGRAM_BOT_TOKEN`; обрезается только trailing
      whitespace, пустые/отсутствующие/не-UTF-8 значения отклоняются; возвращается
      `Redacted<String>`, ошибки не содержат значения. Пароль OpenCode остаётся на Phase 2.2/2.3.
    - `--check-config` остаётся без побочных эффектов: не трогает state dir, lock, токен и сеть.
  - Poller (`ghost-linkd/src/poller.rs`): `allowed_updates` = `message`, `callback_query`,
    `stopped_message_generation`, `timeout` 25 c. Порядок: `getUpdates` → `admit_update` →
    запись принятого сообщения в inbox → только после успешной записи сдвиг offset → dispatch
    (повторный `getUpdates` с offset только на следующей итерации). Отклонённые (не allowlist,
    группа, нет отправителя) и неподдерживаемые updates логируются без текста/ID-спама, offset
    сдвигается, в БД не пишутся; дубликат `update_id` не создаёт строку и не dispatches повторно.
    Dispatch: `received -> dispatching`, `sendMessage` со stub-ответом, затем `done`; ошибка
    `sendMessage` оставляет строку в `dispatching` и возвращает ошибку (внешний цикл уходит в
    backoff). Ответы: `/start`, `/help`, `/new`, `/status` и plain text — честные заглушки о том,
    что OpenCode-бэкенд ещё не подключён; текст сообщений не логируется.
  - Runtime (`main.rs`): после конфига/логирования — state dir, lock, `Store::open`,
    `load_telegram_token`, `TelegramClient::new`, `deleteWebhook`, `setMyCommands` с
    `BotCommand::default_commands()`, затем бесконечный цикл `poll_once` с backoff 1 c → 2× до 30 c
    и сбросом после успеха; SIGINT/graceful shutdown не входят в 2.1b. Ошибки старта/цикла
    логируются без секретов и завершают процесс с ненулевым кодом; реальные сетевые вызовы
    Telegram не выполнялись.
  - Зависимости (последние совместимые, ADR-0002): `rusqlite` 0.44.0 (`bundled`, `cache`, без
    default features), `thiserror` 2.0.27, `tokio` 1.55.1 (в runtime: `macros`, `rt-multi-thread`,
    `time`, `signal`; в dev также `net`, `io-util`), path-зависимости `ghost-link-tg` и
    `ghost-link-store` 0.1.0-alpha.0, `fs4` 1.1.1; dev-зависимости `tempfile` 3.27.0 и
    `serde_json` 1.0.157. `Cargo.lock` обновлён; `deny.toml` не менялся — новые лицензии уже
    разрешены, `cargo deny check` (0.22.3) проходит.
  - Тесты Phase 2.1b: `ghost-link-store` — 9 integration (схема/`user_version`, CHECK статуса,
    new/duplicate insert без изменения строки, строгие переходы, `None`/`Some` текст, `0600`,
    reopen, отказ более новой версии схемы, redacted Debug); `ghost-linkd` — 56 unit + 8 CLI
    integration (poller: 10 тестов на loopback mock Bot API — порядок
    `getUpdates` без offset → `sendMessage` → следующий `getUpdates` с `offset = update_id + 1`,
    stranger/group silence, duplicate/redelivery и pre-existing строка, unsupported, plain text,
    batch-порядок, ошибка `sendMessage`, mapping всех команд; state dir 8, credentials 5, lock 3,
    config/logging без регрессий; CLI: `--help`, side-effect-free `--check-config`, env
    `GHOSTLINK_STATE_DIR`, создание state dir/БД/lock, чистый отказ без токена и отказ второго
    экземпляра при занятом lock). Всего в workspace 103 теста: core 17 unit + 1 doctest, tg 12
    integration, store 9 integration, ghost-linkd 56 unit + 8 integration. Реальные ID/токены не
    использовались (`123456789`, `test-token`), сеть только loopback.
  - Ограничения Phase 2.1b: OpenCode-адаптер и реальные команды (`/new`, `/status`, prompt) не
    реализованы; outbox/retry-персистентность, startup replay inbox, обработка
    `callback_query`/`stopped_message_generation`, `interrupt`, stale-message подтверждение,
    graceful shutdown — в следующих фазах; при сбое `sendMessage` строка остаётся `dispatching`
    (и последующие строки батча — `received`) до будущего recovery/outbox; живые вызовы Telegram и
    target-host `LoadCredential=` ещё не проверялись.
- Phase 2.1a завершён (2026-12-29): `ghost-link-core::ingress` — pure `ChatKind`, `MessageUpdate`,
  `RejectReason`, `AcceptedUpdate`, `Admission`, `admit_update` (allowlist по `from.id` → private
  chat; без текста в причинах отказа) и строгий `parse_command` для `/start`, `/help`, `/new`,
  `/status` с опциональным `@botname`; `Debug` редактирует текст. `ghost-link-tg` — token-safe
  async-клиент (`deleteWebhook`, `setMyCommands`, `getUpdates` с `timeout`/`allowed_updates`/
  опциональным `offset` и HTTP-таймаутом `timeout + 10s`, `sendMessage`), HTTPS или loopback HTTP
  без credentials/query/fragment, редиректы отключены, ошибки санитизированы, API-ошибки сохраняют
  `error_code`/`description`/`retry_after`. 17 core unit + 1 doctest, 12 tg integration на
  loopback mock.
- Phase 1.1 завершён: workspace (`resolver = "3"`), крейты `ghost-link-core`, `ghost-link-tg`,
  `ghost-link-opencode`, `ghost-link-store`, бинарь `ghost-linkd`; Rust 1.101.0, edition 2024,
  `unsafe_code = "forbid"`; CI job `Rust checks` (fmt, clippy `-D warnings`, test, `cargo deny
  check` 0.22.3). Конфигурация TOML с fail-fast валидацией, CLI `--config`/`--check-config`,
  `tracing`-логирование без секретов/путей/ID, `Redacted<T>`.
- Phase 1.2 (dev-часть) завершён: `deploy/opencode/opencode.json` (OpenCode 2.7.0 baseline
  permissions без секретов), `deploy/systemd/ghost-linkd.service` и `opencode.service`
  (`ghostlink`/`agent`, hardening, `LoadCredential=`), `scripts/isolation-check.sh` (bubblewrap
  9/9 PASS), `docs/isolation/2026-12-29-bubblewrap-sandbox.md` (15/15 live-проверок OpenCode
  2.7.0, включая `execute`/`opencode_api` deny, `*.env*` deny, `edit`/`shell` ask).
- Проверки Phase 2.1b: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked -- -D warnings`, `cargo test --workspace --all-features --locked`,
  `cargo deny check` (0.22.3), `./scripts/check-repo.sh`, `python3 scripts/check-config.py`,
  markdownlint (Node 26), gitleaks — см. PR CI. Все проверки Phase 2.1b прошли локально:
  fmt/clippy/test (103 теста), cargo-deny (advisories/bans/licenses/sources ok), check-repo,
  check-config, markdownlint (0 issues), gitleaks (no leaks), check-pr-title.

## Последний значимый шаг

- 2026-12-29 — Phase 2.1b: добавлены SQLite inbox (`ghost-link-store`), single-instance lock,
  state-dir resolution, загрузка Telegram-токена, long-polling loop с offset-after-inbox,
  duplicate suppression и stub-командами; обновлены docs/state/roadmap/README/CHANGELOG
  ([Issue #17](https://github.com/code-warlord-dev/ghost-link/issues/17),
  [PR #18](https://github.com/code-warlord-dev/ghost-link/pull/18)); Gate G1 остаётся открыт до
  проверки на целевом хосте.

## Блокеры

- Gate G1 требует целевой хост с root/sudo: создать `ghostlink`/`agent`, выдать ACL только на
  разрешённые проекты, установить и запустить systemd units, проверить `LoadCredential=` и
  target-host read-тесты (см. `docs/isolation.md`).
- Phase 1.3 требует тестовый Telegram-бот токен и реальные/тестовые credentials на целевом хосте
  для проверки доставки через `LoadCredential=`; код Phase 2.1b проверен только против mock Bot
  API, без живого токена и сети.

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
