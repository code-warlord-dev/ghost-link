# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 2.2 завершён; следующий — Phase 2.3 (core run state machine + OpenCode wiring).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое логирование,
deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap, pure ingress
filter/парсинг команд, token-safe Telegram Bot API клиент, SQLite inbox с миграциями,
single-instance lock, long-polling runtime со stub-ответами и тонкий OpenCode HTTP/SSE адаптер
(mock/fixture-tested) готовы; демон ещё не подключён к OpenCode, Gate G1/Phase 1.3 ждут целевой
хост; решения D1–D4 приняты.

## Сейчас

- Phase 2.2 завершён (2026-12-29): `ghost-link-opencode` — тонкий адаптер OpenCode 2.7.0:
  - `OpencodeClient::new(base_url: Url, password: Redacted<String>, request_timeout: Duration)`:
    только loopback HTTP(S) (`localhost`, `127.0.0.0/8`, `::1`), root path, без credentials/query/
    fragment; redirects отключены, Basic auth `opencode:<password>` (без `auth_token` в URL),
    `Debug` редактирует пароль и не печатает URL; ошибки санитизированы (без пароля,
    `opencode:<...>`, base64 Basic и URL; transport через `.without_url()`). `OpencodeError`:
    `InvalidBaseUrl`, `InvalidTimeout`, `InvalidRequest`, `Transport`, `Api { status, tag, message }`,
    `InvalidResponse`, `VersionMismatch`.
  - Методы: `health` (`GET /api/info`, обязательный JSON Content-Type, проверка
    `version == "2.7.0"`, отклонение HTML/не-JSON 200), `create_session` (`POST /api/session`,
    optional `id`/`title`, `location.directory`), `prompt` (`POST /api/session/{id}/prompt`, `text`,
    optional `id`, `delivery: queue|steer`, `resume`; один HTTP-запрос без retry/авто-replay),
    `interrupt` (`?resume=true|false`), `reply_permission` (`decision: once|always|reject`,
    ожидается 204), `saved_permissions` (`location[directory]` query-encoded),
    `delete_saved_permission`, `reply_form` (`{"answer": ...}`), `cancel_form` (optional `message`
    query-encoded; ожидается 204).
  - SSE: ручной инкрементальный `SseParser` (произвольные границы чанков, CRLF/LF, multi-line
    `data:`, комментарии/heartbeat, игнор `id:`/`retry:`/`event:`, неизвестные типы событий не
    ломают поток) и `OpencodeClient::event_stream` + `EventStream::next_event` для `GET /api/event`
    (`Accept: text/event-stream`, Basic auth, без общего request timeout; connect timeout).
    Автоматический reconnect/backoff и reconcile не реализованы — остаются Phase 2.3.
  - Типизированные модели/декодеры: `ServerInfo`, `CreateSessionRequest`, `Session`,
    `PromptRequest`, `PromptInboxItem`, `InterruptResult`, `PermissionDecision`, `SavedPermission`,
    `ServerEvent`, `PermissionRequest`, `PermissionReplied`, `FormInfo`/`FormField`/`FormOption`/
    `FormState`, `FormReplied`, `FormCancelled`; `decode_permission_asked`,
    `decode_permission_replied`, `decode_form_created`, `decode_form_replied`,
    `decode_form_cancelled`.
  - Зависимости (последние совместимые, ADR-0002): `reqwest` 0.13.5 (`json`, `rustls`, без default
    features), `serde` 1.0.230 (`derive`), `serde_json` 1.0.157, `thiserror` 2.0.27, `url` 2.5.9,
    `base64` 0.23.1 (скраббинг Basic-заголовка в ошибках), path-зависимость `ghost-link-core`
    0.1.0-alpha.0; dev `tokio` 1.55.1 (`macros`, `rt-multi-thread`, `net`, `io-util`, `time`).
    `Cargo.lock` обновлён; `deny.toml` не менялся — `cargo deny check` (0.22.3) проходит.
  - Тесты Phase 2.2: 49 новых (3 unit в `client.rs`, 16 fixture contract в `tests/contract.rs`,
    26 loopback mock HTTP/SSE в `tests/mock_server.rs`, 4 validation в `tests/validation.rs`);
    всего в workspace 152 теста. Реальные OpenCode/Telegram-серверы и секреты не использовались.
  - Ограничения: `ghost-linkd` по-прежнему не подключён к OpenCode и отвечает stub-сообщениями;
    reconnect/backoff/jitter SSE, reconcile, run state machine, permission/form UX и команды
    `/new`/`/status` — Phase 2.3+; живой OpenCode 2.7.0 и target-host Gate G1 не проверялись.
- Phase 2.1 (Telegram polling/inbox, SQLite store, single-instance lock) и Phase 1.1/1.2 dev
  завершены ранее; Gate G1 и Phase 1.3 ждут целевой хост с root и тестовым ботом.

## Последний значимый шаг

- 2026-12-29 — Phase 2.2: добавлен OpenCode 2.7.0 HTTP/SSE адаптер и contract+mock тесты; обновлены
  roadmap, README, architecture, STATE, NEXT и CHANGELOG
  ([Issue #19](https://github.com/code-warlord-dev/ghost-link/issues/19),
  [PR #20](https://github.com/code-warlord-dev/ghost-link/pull/20)); демон ещё не подключён к
  OpenCode; Gate G1 остаётся открыт до проверки на целевом хосте.

## Блокеры

- Gate G1 требует целевой хост с root/sudo: создать `ghostlink`/`agent`, выдать ACL только на
  разрешённые проекты, установить и запустить systemd units, проверить `LoadCredential=` и
  target-host read-тесты (см. `docs/isolation.md`).
- Phase 1.3 требует тестовый Telegram-бот токен и реальные/тестовые credentials на целевом хосте
  для проверки доставки через `LoadCredential=`; код проверен только против mock Bot API и
  loopback mock OpenCode, без живых токенов и сети.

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
