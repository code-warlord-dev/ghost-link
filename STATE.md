# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 3.2 завершён (2026-12-29: OpenCode forms/questions — форма как HTML или
документом до кнопок, option-кнопки и Cancel, многошаговые формы с durable state, свободный
текст, TTL-отмена через `cancel_form`, очистка по `form.replied`/`form.cancelled`, reconcile и
завершению run, SQLite schema v5); Phase 3.3 native Stop остаётся pending; следующий — Phase 3.4
(work context: `/projects`/`/project`, `/sessions`/`/resume`, `/models`/`/model`, более богатый
`/status`).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое
логирование, deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap,
pure ingress/парсинг команд включая `/cancel` (`/stop`), token-safe Telegram Bot API клиент,
SQLite schema v5 (`inbox`, `chat_state`, `runs`, `pending_actions`, `pending_forms`,
`queued_prompts`) с пошаговыми миграциями v1→v5, single-instance lock, long-polling runtime,
OpenCode HTTP/SSE адаптер, busy-кнопки/очередь, formatted output/документы, permission
confirmations (Phase 3.1) и form/questions (Phase 3.2) готовы (mock-tested). Streaming (draft),
outbox и work context ещё не реализованы. Gate G1 закрыт, Phase 1 завершён (включая live-run
Phase 1.3 с тестовым токеном и mock OpenCode); production caveats сохраняются.

## Сейчас

- Phase 3.2 завершён (2026-12-29): обработка OpenCode форм/вопросов реализована и покрыта
  loopback mock-тестами.
  - `ghost-link-core::ingress`: `CallbackAction` расширен `FormOption` (`fo:<key>:<index>`,
    канонический индекс 0–9999) и `FormCancel` (`fc:<key>`), оба ≤64 байт, ключ 16–32 lowercase
    hex; строгий парсер возвращает `(action, key, option_index)`, `AcceptedCallback::option_index`,
    `is_form()`, `MAX_FORM_OPTION_INDEX`; busy/permission форматы не изменены.
  - `ghost-link-store` schema v5 (`SCHEMA_VERSION = 5`): пошаговая миграция v4→v5 сохраняет
    inbox/chat_state/runs/pending_actions/queued_prompts и permission-строки; `pending_actions`
    получает `form_id` (индекс + partial unique index на один активный form action), добавлена
    таблица `pending_forms` (`form_id` PK, session/chat/from, title, fields_json, current_field,
    answers_json, status active/submitting/settled/cancelled, created_at/expires_at/settled_at,
    message_id). Вид `form_choice`; redacted `Debug` для title/полей/опций/ответов/ключей;
    атомарные `create_pending_form`, `answer_form_option_by_key`, `answer_form_text`,
    `cancel_pending_form_by_key`, `claim_pending_form_for_cancel`, `claim_expired_form_action`,
    `claim_expired_form`, `finalize_pending_form`, `invalidate_pending_form_for_event`,
    `invalidate_pending_forms_for_session`, list/get/message-id методы; контент формы очищается в
    SQLite при submitting/terminal/settle/cancel/expiry.
  - `ghost-linkd`: `form.created`/`form.replied`/`form.cancelled` обрабатываются только для сессии
    с активным run; дубликаты form ID и события без активного run игнорируются; malformed/unknown
    `form.*` безопасно логируются без содержимого. Полный контент формы (title, все поля,
    описания, type, options с label/description, free-text hint) рендерится как Telegram HTML с
    экранированием; при >3500 UTF-16 единиц отправляется документ `form-request-<short>.txt` до
    контролов; ошибка доставки документа/контролов не показывает answer-кнопки, уведомляет чат и
    fail-safe отменяет форму через `cancel_form` один раз. Option-поля показывают кнопки
    `fo:<key>:<index>` и Cancel (`fc:<key>`), формы с несколькими полями идут последовательно с
    новым prompt/keyboard на поле и накоплением ответов; последний ответ отправляет полный
    `answer` map одним `reply_form` (без авто-повтора). Свободный текст владельца (не slash
    команда) уходит в текущее поле, если `custom: true` или options пусты, и никогда не создаёт
    prompt/busy action; option-only поле отвечает напоминанием; многошаговые text+option формы
    поддерживаются. Cancel и TTL expiry атомарно claim-ят форму и все её actions и один раз шлют
    `cancel_form` (Cancel: `Cancelled from Telegram`), снимают клавиатуры и уведомляют чат;
    `form.replied`/`form.cancelled` чистят локальное состояние/клавиатуры без backend-вызовов;
    termination run (`Done`/`Failed`/`Aborted`) и `/cancel` через финализацию очищают form UI;
    reconcile подхватывает/истекает сохранённые формы, досылает недоставленный prompt и чистит
    `submitting` без повторной отправки. Фоновые expiry-задачи используют общий
    `expiry_tasks`/`AbortHandle`; `editMessageReplyMarkup` снимает stale-клавиатуры best-effort.
  - Безопасность/инварианты: I1/I2 (allowlist + private chat до callback/data и маршрутизации
    текста), I4 (без `--auto`), I5 (один активный run), I6 (нет авто-повтора prompt/формы), I7
    (одноразовые TTL form actions, привязанные к from.id/chat/session/form, проверка option index по
    сохранённым опциям, полный контент/документ до контролов, fail-closed), I10/I11 (содержимое
    формы/ответы/ключи не логируются, redacted `Debug`, очистка state после settle/cancel/expiry).
    I3/I8/I9/I12 не затронуты.
  - Тесты: 339 тестов + 1 doctest (core 37, opencode 57, store 36, tg 28, ghost-linkd 172 unit +
    9 CLI); новые +20: core +1 (`form_callbacks_enforce_admission_and_strict_option_indices`),
    store +6 (schema v5 миграция, round-trip/redaction/validation, option multi-field submit,
    text routing/option-only, cancel/expiry/fail-safe claims, event/session invalidation),
    ghost-linkd +13 (form rendering/dedup, long form document/failures, option multi-field/reply
    failure, free text/reminder, slash/terminal cleanup, Cancel success/failure/409 race, TTL
    expiry/late callbacks, expired option callback, reconcile expiry/resume/submitting, settlement
    events, next-field failure, poller form callback admission). Реальная сеть/секреты не
    использовались; новых внешних зависимостей нет (`serde` добавлен явной зависимостью
    `ghost-link-store`, уже был в workspace lockfile); `deny.toml` не менялся.
  - Ограничения Phase 3.2: `reply_form`/`cancel_form` вызываются после атомарного claim — узкое
    crash-окно может потерять ответ/отмену, но не дублирует их; при ошибке `reply_form` повтора
    нет, локальное состояние/клавиатуры очищаются, форма на стороне OpenCode может остаться
    pending до завершения/отмены run; форма в `submitting` после рестарта чистится reconcile без
    повторной отправки (OpenCode-side cancel не вызывается); снятие клавиатур best-effort (при
    ошибке `editMessageReplyMarkup` одноразовый TTL/kind всё равно отклоняет повтор); финализация
    run очищает локальный form UI без `cancel_form` (как permission UI); при нескольких активных
    формах в одной сессии/чате свободный текст уходит в самую раннюю активную форму; формы без
    активного run игнорируются; `/status` пока не показывает формы/project/model (Phase 3.4);
    native Stop (Phase 3.3) и work context (Phase 3.4) впереди; live stack на целевом хосте всё
    ещё на более ранней сборке и не передеплоен на Phase 3.1/3.2 — передеплой выполняет
    оркестратор после merge.
- Phase 3.1 завершён (2026-12-29): OpenCode permission confirmations — HTML/документ до кнопок,
  Once/Always/Deny с TTL, Always preview точного правила `save[]`, reject очищает siblings и
  клавиатуры, expiry auto-deny, `permission.replied` cleanup, reconcile/terminal cleanup,
  schema v4; см. `CHANGELOG.md`.
- Phase 2.1–2.4 завершены ранее (2026-12-29): Telegram polling/runtime/inbox/lock, OpenCode
  HTTP/SSE адаптер, `/new`, plain prompts, `/status`, `/cancel` (`/stop`), busy Queue/Interrupt
  кнопки, локальная очередь, reconnect/reconcile, safe Markdown→HTML, UTF-16 splitting,
  `sendDocument` для длинных ответов; см. `CHANGELOG.md`.
- Phase 1 завершён и Gate G1 закрыт (2026-12-29): целевой хост проверен (отдельные OS-пользователи
  `agent`/`ghostlink`, ACL, исправленный `opencode.service`, `LoadCredential=`, baseline
  permissions и live tool-calls, rollback/cleanup); Phase 1.3 live-run пройден (`/start`, `/new`,
  `/status`, plain prompt → mock reply; `ghost-linkd` active, `NRestarts=0`, секреты не
  логировались). Доказательства: `docs/isolation/2026-12-29-target-host-verification.md`.

## Последний значимый шаг

- 2026-12-29 — Phase 3.2: OpenCode forms/questions (option buttons, multi-field durable state,
  free-text answers, Cancel/expiry `cancel_form` once, settlement events, reconcile cleanup,
  schema v5), тесты и документация (Issue #40; PR будет добавлен после открытия).

## Блокеры

- Блокеров для разработки нет.
- Production readiness (caveats, не блокеры): заменить mock provider в `/etc/opencode/opencode.json`
  на реального доверенного провайдера с неизменным 10-rule baseline; решить, включать ли
  `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled); решить судьбу/ротацию
  тестового бот-токена и credentials (секреты не печатать/не коммитить); передеплоить текущий main
  (Phase 3.1/3.2) на целевой хост и повторить live smoke/form+permission проверки с mock provider,
  затем с реальным провайдером.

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
