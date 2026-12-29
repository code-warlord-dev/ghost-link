# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 2.3b завершён (main); Gate G1 закрыт на целевом хосте (2026-12-29); следующий
кодовый шаг — Phase 2.3c (busy buttons, callback routing, `/cancel`); Phase 1.3 live-запуск
`ghost-linkd.service` ждёт реальный тестовый токен.
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое логирование,
deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap, pure ingress
filter/парсинг команд, token-safe Telegram Bot API клиент, SQLite schema v2 (`inbox`, `chat_state`,
`runs`) с миграциями, single-instance lock, long-polling runtime и OpenCode HTTP/SSE адаптер
готовы; демон подключён к OpenCode для `/new`, текстовых промптов и `/status`, подписан на SSE с
reconnect/backoff+jitter и reconcile, доставляет финальные ответы и уведомления о сбоях
(mock-tested); busy UX/confirmations/streaming ещё нет; Gate G1 закрыт на целевом хосте
(изоляция, ACL, исправленный `opencode.service` с `XDG_CONFIG_HOME=/etc`, `LoadCredential=`, read и
tool-call проверки); Phase 1.3 live-запуск `ghost-linkd.service` ждёт реальный тестовый токен, а
mock provider в `/etc/opencode/opencode.json` нужно заменить перед эксплуатацией; решения D1–D4
приняты.

## Сейчас

- Gate G1 (изоляция) закрыт на целевом хосте (2026-12-29): созданы системные пользователи `agent`
  (956:956) и `ghostlink` (955:955); проверены права/ACL синтетического проекта
  `/srv/ghostlink/projects/test-app`, root-only credentials и `LoadCredential=` (transient unit,
  `CREDENTIALS_OK`); исправлен `opencode.service` — `XDG_CONFIG_HOME=/etc` вместо
  `/etc/opencode`, чтобы OpenCode читал `/etc/opencode/opencode.json` без `EROFS` при read-only
  `/etc`; fixed unit проверен без drop-in: 20/20 runtime system checks, `/api/info` 401/200 JSON
  2.7.0, `/api/agent` 10 baseline rules (27 всего), 16/16 live tool-call проверок, 42/42 OS
  isolation read tests, rollback worktree PASS, cleanup 27/27 PASS; порты 4096/14099 закрыты, чужая
  служба на 49374 не затронута. Юниты остаются installed/disabled/inactive; mock provider в
  `/etc/opencode/opencode.json` и placeholder credentials — тестовые, заменить перед эксплуатацией.
  Доказательства: `docs/isolation/2026-12-29-target-host-verification.md`.
- Phase 2.3b завершён (2026-12-29): базовая связка Telegram ↔ OpenCode.
  - `ghost-linkd::credentials`: загрузка пароля OpenCode из
    `$CREDENTIALS_DIRECTORY/opencode_password` (приоритет при заданном `CREDENTIALS_DIRECTORY`)
    или `OPENCODE_PASSWORD`, обрезка trailing whitespace, отклонение отсутствующего/пустого/не
    UTF-8 значения, возврат `Redacted<String>` без логирования значения; Telegram token loading
    без изменений. В `run_daemon` оба credential загружаются до сетевых вызовов, при ошибке
    старт завершается чисто; `OpencodeClient` создаётся с `config.opencode.url` и
    `timeouts.http_request_secs`; недоступность OpenCode на старте не требуется.
  - Команды и диалог (`dialogue.rs`): `/start` и `/help` — статические тексты; `/new` создаёт
    сессию с клиентским `ses_<uuid>` ID в детерминированном первом по имени проекте из
    `[projects]` (временная замена `/project`), `location.directory`, title `"GhostLink"`,
    сохраняет `chat_state`; при активном run текущей сессии отвечает отказом, при ошибке
    OpenCode — честным сообщением без сохранения mapping. Plain text автосоздаёт сессию при
    необходимости, проверяет активный run (busy-текст без inline-кнопок), создаёт run `running`
    с клиентским `msg_<uuid>` prompt ID, отправляет ровно один prompt (`delivery: queue`,
    `resume: true`); при ошибке prompt API переводит run в `failed`, отвечает честно и никогда не
    повторяет prompt автоматически; при успехе сразу ничего не пишет. `/status` проверяет
    `health()` с таймаутом, показывает `connected (version …)` или `unavailable` и статус
    активного run; работает при недоступном OpenCode.
  - SSE и reconcile (`events.rs`, `dialogue.rs`): параллельный цикл подписки на `/api/event` с
    bounded exponential backoff 1s→30s и jitter (`ReconnectBackoff`, unit-тестируемо); на каждом
    (пере)подключении reconcile активных run через `active_sessions()` и `session_messages()`.
    События `session.execution.succeeded` / `.failed` / `.interrupted` завершают run: финальный
    текст assistant извлекается из сообщений и отправляется в Telegram чанками до 4096 символов
    по UTF-8 границам, затем run переходит в `done` (для `awaiting_input` через `running`);
    failure/interrupted переводят в `failed`/`aborted` и шлют краткое уведомление без сырого
    текста ошибки; пустой ответ — fallback-уведомление и `failed`; неизвестные события и события
    без активного run игнорируются. Reconcile проверяет ID последнего user-сообщения против
    `prompt_message_id`, чтобы не выдать старый ответ за новый, и никогда не вызывает `prompt`;
    частичный ответ после падения OpenCode помечается `failed` с уведомлением без replay.
    `Store::active_runs()` добавлен для обхода активных run.
  - Тесты: 222 в workspace (рост с 180): `ghost-linkd` 96 unit + 9 CLI, новые loopback mock
    Telegram/OpenCode серверы на ephemeral-портах с проверкой Basic auth; покрыты credentials,
    `/new`, plain text/автосоздание сессии, busy, prompt failure без retry, дубликаты Telegram
    update, SSE success/failure/interrupted, fallback, chunking, disconnect/reconnect reconcile,
    restart-like reconcile без prompt, backoff/jitter; реальная сеть/секреты не использовались.
  - Зависимости: добавлен `uuid` 1.30.0 (feature `v4`); `deny.toml` не менялся, `cargo deny check`
    проходит. `ghost-link-opencode` подключён к `ghost-linkd`.
  - Ограничения: busy-session inline-кнопки Queue/Interrupt-and-send, `callback_query`, pending
    actions с TTL и `/cancel` — Phase 2.3c; streaming/documents/rich formatting и permission/form
    confirmations — Phase 2.3c/2.4. При ошибке отправки финального ответа run остаётся активным и
    доставка повторяется только при следующем reconcile (outbox — Phase 4); crash после успешной
    отправки финального ответа, но до перехода run в `done`, может привести к повторной отправке
    информационного сообщения при reconcile. `/new` использует первый проект из `[projects]` до
    появления `/project`.
- Phase 2.3a завершён (2026-12-29): `ghost-link-core::run` (статусы, переходы, busy/prompt
  решения, dispatch certainty), schema v2 (`chat_state`/`runs`, partial unique index один активный
  run на сессию), OpenCode read-методы `session_messages`/`active_sessions` (см. CHANGELOG).
- Phase 2.2 (OpenCode HTTP/SSE адаптер) и Phase 2.1 (Telegram polling/inbox, single-instance lock)
  завершены ранее; Gate G1 закрыт на целевом хосте; Phase 1.3 live-запуск ждёт реальный тестовый
  токен и замену mock provider.

## Последний значимый шаг

- 2026-12-29 — Gate G1: исправлен `opencode.service` (`XDG_CONFIG_HOME=/etc`, OpenCode читает
  `/etc/opencode/opencode.json` без `EROFS`), добавлен санитизированный отчёт о target-host
  проверке `docs/isolation/2026-12-29-target-host-verification.md` (OS users, ACL, 20/20 runtime
  checks, `/api/info` 401/200 2.7.0, `/api/agent` 10 baseline rules / 27 total, 16/16 live tool
  calls, 42/42 OS isolation read tests, `LoadCredential=`, rollback, cleanup 27/27), обновлены
  isolation, roadmap, README, docs/README, STATE, NEXT и CHANGELOG; Gate G1 закрыт на целевом
  хосте, Phase 1.3 live-запуск с реальным тестовым токеном и заменой mock provider остаётся
  открытым ([Issue #25](https://github.com/code-warlord-dev/ghost-link/issues/25),
  [PR #26](https://github.com/code-warlord-dev/ghost-link/pull/26)).

## Блокеры

- Phase 1.3 live-запуск: `/etc/ghostlink/credentials/telegram_bot_token` на целевом хосте сейчас
  пустой/placeholder, `/etc/opencode/opencode.json` содержит тестовый mock provider, а
  `ghost-linkd.service`/`opencode.service` установлены, но disabled/inactive; нужны реальный
  тестовый Telegram-бот токен, реальный numeric allowlist, замена mock provider, сборка/установка
  текущего `ghost-linkd` и живая проверка Telegram flow, `LoadCredential=` и live isolation.
  Секреты не печатать и не коммитить.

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
