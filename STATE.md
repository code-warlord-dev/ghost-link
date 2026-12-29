# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 2.3a завершён; следующий — Phase 2.3b (wire daemon: `/new`, prompts, SSE
reconnect/reconcile, busy UX).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое логирование,
deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap, pure ingress
filter/парсинг команд, token-safe Telegram Bot API клиент, SQLite schema v2 (`inbox`, `chat_state`,
`runs`) с миграциями, single-instance lock, long-polling runtime со stub-ответами, pure run state
machine и тонкий OpenCode HTTP/SSE адаптер с read-методами для reconcile (mock/fixture-tested)
готовы; демон ещё не подключён к OpenCode, Gate G1/Phase 1.3 ждут целевой хост; решения D1–D4
приняты.

## Сейчас

- Phase 2.3a завершён (2026-12-29): заложены основы для безопасной доставки prompt и reconcile.
  - `ghost-link-core::run` (pure, без I/O и внешних зависимостей): `RunStatus`
    (`running`/`awaiting_input`/`done`/`failed`/`aborted`), `is_active`/`is_terminal`,
    `can_transition_to`/`transition` (Running → AwaitingInput/Done/Failed/Aborted; AwaitingInput →
    Running/Failed/Aborted; self-переходы запрещены, terminal не возрождается),
    `RunTransitionError`, lowercase `as_str`/`Display`/`FromStr`/`TryFrom<&str>`;
    `BusyChoice`/`PromptAction`/`decide_prompt_action` (нет активного run → `StartNow`; активный run
    без выбора → `BusyChoiceRequired`; с выбором → `Queue`/`InterruptAndSend`);
    `DispatchState::{NotSent, Uncertain, Accepted}` с `automatic_retry_allowed()` только для
    `NotSent`. 12 unit-тестов, всего в core 29 тестов.
  - `ghost-link-store`: `SCHEMA_VERSION = 2`; пошаговая миграция `v1 → v2` в транзакции сохраняет
    существующие строки `inbox`; неподдерживаемая версия > 2 отклоняется.
    - `chat_state`: `chat_id PRIMARY KEY`, nullable `session_id`, `updated_at`;
      `get_session`/`set_session`/`clear_session` (очистка ставит `NULL`, возвращает `true` только
      если сессия была; пустой/пробельный session ID → `StoreError::InvalidInput`).
    - `runs`: `id INTEGER PRIMARY KEY AUTOINCREMENT`, `chat_id`, `session_id`, nullable
      `prompt_message_id`, `status` с CHECK по пяти статусам, `created_at`/`updated_at`; частичный
      уникальный индекс `runs_one_active_per_session` на `session_id` WHERE status IN
      (`running`,`awaiting_input`). `RunRecord` с безопасным ручным `Debug`, `active_run`,
      `get_run`, `create_run` (дубликат активного run → `StoreError::ActiveRunExists { session_id }`),
      `transition_run` (валидация через core, недопустимый переход →
      `StoreError::InvalidRunTransition { from, to }`, отсутствующий run → `Ok(false)`, terminal не
      возрождается). 8 новых тестов в `tests/store.rs` (всего 17); проверены миграция v1 с
      сохранением inbox, уникальность на уровне SQLite, CHECK-ограничение и персистентность.
  - `ghost-link-opencode`: read-методы для reconcile.
    - `session_messages(session_id)` — `GET /api/session/{id}/message`, реальный формат
      `{data, cursor}` (fixtures `messages-text.json`, `messages-permission-once.json`,
      `messages-form-reply.json`; OpenAPI `SessionMessagesResponse`), типизированные
      `SessionMessage`/`MessageContent`/`MessageTime`/`MessageError`, проверка непустого `id`
      сообщения, `cursor` пока игнорируется (пагинация — при необходимости в 2.3b).
      `SessionMessage::assistant_text()`/`text()` и `assistant_text(&[SessionMessage])`
      конкатенируют text-части assistant `content` (reasoning/tool игнорируются, пустые partial
      пропускаются, берётся самый свежий непустой ответ в newest-first списке).
    - `active_sessions()` — `GET /api/session/active`: `{data: {}}` при idle и
      `{data: {"ses...": {"type": "running"}}}` при активных сессиях (OpenAPI `SessionActive`,
      `restart-reconcile.json`); возвращает отсортированные ID, неизвестное состояние —
      `InvalidResponse`.
    - Оба метода: один HTTP-запрос без retry, Basic auth, санитизированные ошибки. Добавлено 8
      тестов (3 fixture contract, 5 loopback mock); в `ghost-link-opencode` теперь 57 тестов
      (3 unit, 19 contract, 31 mock, 4 validation). Всего в workspace 180 тестов.
  - Ограничения: `ghost-linkd` по-прежнему не подключён к OpenCode и отвечает stub-сообщениями;
    SSE reconnect/backoff/jitter, reconcile-цикл, привязка run state machine к демону, busy UX,
    `/new`/`/status`, pending actions/outbox и permission/form UX — Phase 2.3b+.
- Phase 2.2 (OpenCode HTTP/SSE адаптер, 49 тестов) и Phase 2.1 (Telegram polling/inbox,
  single-instance lock) завершены ранее; Gate G1 и Phase 1.3 ждут целевой хост с root и тестовым
  ботом.

## Последний значимый шаг

- 2026-12-29 — Phase 2.3a: добавлены core run state machine, SQLite schema v2
  (`chat_state`/`runs` + миграция v1→v2) и OpenCode read-методы (`session_messages`,
  `active_sessions`); обновлены roadmap, README, architecture §6, STATE, NEXT и CHANGELOG
  ([Issue #21](https://github.com/code-warlord-dev/ghost-link/issues/21),
  [PR #PENDING](https://github.com/code-warlord-dev/ghost-link/pull/PENDING)); демон ещё не
  подключён к OpenCode; Gate G1 остаётся открыт до проверки на целевом хосте.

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
