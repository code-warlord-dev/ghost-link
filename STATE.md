# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 3.4a завершён (2026-12-29: trusted work context — `/projects`,
`/project <name>`, `/sessions`, `/resume <session-id>`, создание сессии в выбранном доверенном
проекте, richer `/status` с project/session/pending counts, SQLite schema v6); Phase 3.3 native
Stop остаётся pending; следующий — Phase 3.4b (`/models`/`/model` и строка model в `/status`).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое
логирование, deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap,
pure ingress/парсинг команд включая `/cancel` (`/stop`) и команды work context, token-safe
Telegram Bot API клиент, SQLite schema v6 (`inbox`, `chat_state` с выбранным проектом, `runs`,
`pending_actions`, `pending_forms`, `queued_prompts`) с пошаговыми миграциями v1→v6,
single-instance lock, long-polling runtime, OpenCode HTTP/SSE адаптер (включая list/get
sessions), busy-кнопки/очередь, formatted output/документы, permission confirmations (Phase 3.1),
form/questions (Phase 3.2) и trusted project/session context (Phase 3.4a) готовы (mock-tested).
Streaming (draft), outbox, `/models`/`/model` и native Stop ещё не реализованы. Gate G1 закрыт,
Phase 1 завершён (включая live-run Phase 1.3 с тестовым токеном и mock OpenCode); production
caveats сохраняются.

## Сейчас

- Phase 3.4a завершён (2026-12-29): trusted work context реализован и покрыт loopback mock-тестами.
  - `ghost-link-core::ingress`: `Command` расширен вариантами `Projects`, `Sessions`,
    `Project(String)`, `Resume(String)`; строгий парсер с аргументами (`parse_command_input`,
    `CommandParse`, `CommandError`) различает валидную команду, некорректную slash-команду и
    обычный текст; `/start`/`/help`/`/new`/`/status`/`/cancel`/`/stop`/`/projects`/`/sessions`
    остаются no-argument, `@botname` и пробелы поддержаны; `/project` принимает ровно один
    непустой аргумент (1–64 символа, без `/`, `\`, пробелов/control, не `.`/`..`/`..`-сегментов),
    `/resume` — ровно один безопасный session-id (1–128 ASCII alnum/`_`/`-`); ошибки не содержат
    raw args; `Debug` `Command` редактирует аргументы; экспортированы `is_valid_project_name_arg`,
    `is_valid_session_id`.
  - `ghost-link-store` schema v6 (`SCHEMA_VERSION = 6`): пошаговая миграция v5→v6 добавляет
    `chat_state.project_name TEXT NULL` с сохранением всех строк; `get_project`, `set_project`
    (не затирает session), `set_project_and_clear_session` (атомарно меняет проект и очищает
    session), валидация имени проекта (непустое, ≤64 символов, без whitespace/control);
    `set_session`/`clear_session` не затирают project.
  - `ghost-link-opencode`: `SessionInfo` alias; `list_sessions(&Path, limit)` — `GET /api/session`
    с query `directory` (точный абсолютный путь, URL-encoded), `limit` (1–50), `order=desc`,
    `parentID=null`, парсинг `{data:[Session.Info], cursor?}`, проверка непустых id; `get_session`
    — `GET /api/session/{id}` с проверкой безопасного сегмента id, непустого/совпадающего id;
    валидация location в `create_session` (не root, абсолютный UTF-8 путь без `..`); все
    session-методы проверяют безопасный session-id; ошибки API с путём проекта редактируются
    (`[REDACTED]`), как и пароль/base URL; один HTTP-запрос без retry.
  - `ghost-linkd`: `/projects` выводит только имена доверенных проектов из `[projects]`
    (сортировка `BTreeMap`), отмечает текущий; `/project <name>` принимает только ключ конфига,
    отклоняет raw path/unknown с подсказкой `/projects` без эха пути, блокируется при активном run
    текущей сессии (подсказка `/cancel`), при смене проекта атомарно сохраняет выбор и очищает
    session (новый OpenCode session не создаётся), тот же проект — no-op; `/new` и plain-text
    auto-create передают в `POST /api/session` `location.directory` выбранного доверенного
    проекта; stale сохранённое имя проекта вне конфига безопасно откатывается к первому
    сортированному проекту и чинит state (idle session очищается, active session сохраняется);
    `/sessions` read-only (работает при активном run), вызывает `list_sessions` с лимитом 10,
    фильтрует sessions по точному совпадению `.location.directory` (если location присутствует;
    отсутствующий location показывается, т.к. запрос уже отфильтрован OpenCode, но не принимается
    `/resume`), санитизирует/сокращает title (control/whitespace схлопываются, ≤80 символов),
    отмечает текущую сессию, отвечает на none/error без утечек; `/resume <session-id>`
    блокируется при активном run текущей сессии, вызывает `get_session`, требует точное
    совпадение `.location.directory` с текущим доверенным путём (missing/mismatch — отказ),
    проверяет `active_sessions` (ошибка проверки — fail-closed) и локальный active run, сохраняет
    session только после проверок, не создаёт сессию и не шлёт prompt/retry; `/status` показывает
    backend health/version или offline, имя проекта (без пути), session или none, active run и
    per-chat counts pending permission confirmations и active forms, устойчив к ошибкам store;
    `/help` и Telegram command menu обновлены. Логи новых путей не содержат имён проектов, путей,
    title сессий, raw args и содержимого confirmations/forms.
  - Безопасность/инварианты: I1/I2 без изменений (admission до парсинга/действий, unauthorized/
    group silent, backend не вызывается); I8 — проекты только из `[projects]`, raw paths/unknown
    отклоняются, session resume только после точной проверки location текущего доверенного
    проекта, в OpenCode уходит только путь из конфига; I5/I6 — переключение проекта и resume
    блокируются при активном run, prompt не повторяется; I10/I11 — без секретов/реальных ID,
    ошибки клиента и логи без имён/путей/title/raw args.
  - Тесты: 359 тестов + 1 doctest (core 40, opencode 63, store 38, tg 28, ghost-linkd 181 unit +
    9 CLI); новые +20: core +3 (парсинг аргументов/ошибок/валидаторов), opencode +6 (list/get
    fixtures/query/validation/malformed/sanitization/create location), store +2 (v6 миграция,
    project CRUD/взаимодействие с session), ghost-linkd +9 (`/projects`/`/project`,
    switch/active block/selected project auto-create, stale fallback, `/sessions`, `/resume`,
    `/status` counts, malformed commands, empty projects). Реальная сеть/секреты не использовались;
    новых внешних зависимостей нет; `deny.toml` не менялся.
  - Ограничения Phase 3.4a: `/models`/`/model` и строка model в `/status` — Phase 3.4b; native
    Stop (Phase 3.3) pending; точное сравнение location использует конфигурационную строку пути
    без canonicalization (fail-closed при несовпадении/отсутствии location для `/resume`);
    `/sessions` при отсутствующем location доверяет directory-фильтру запроса OpenCode; при
    stale проекте с активным run session сохраняется до завершения run; live stack на целевом
    хосте всё ещё на более ранней сборке и не передеплоен на Phase 3.1–3.4a — передеплой
    выполняет оркестратор после merge.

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
    активного run игнорируются; на момент Phase 3.2 `/status` не показывал формы/project;
    теперь Phase 3.4a показывает project/session/permission/form counts, model — Phase 3.4b;
    native Stop (Phase 3.3) и `/models`/`/model` (Phase 3.4b) впереди; live stack на целевом
    хосте всё ещё на более ранней сборке и не передеплоен на Phase 3.1–3.4a — передеплой
    выполняет оркестратор после merge.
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

- 2026-12-29 — Phase 3.4a: trusted project/session context (`/projects`, `/project <name>`,
  `/sessions`, `/resume <session-id>`, selected-project `/new`/auto-create, richer `/status`,
  schema v6), тесты и документация (Issue #42, PR #PR_NUMBER_PLACEHOLDER).
- 2026-12-29 — Phase 3.2: OpenCode forms/questions (option buttons, multi-field durable state,
  free-text answers, Cancel/expiry `cancel_form` once, settlement events, reconcile cleanup,
  schema v5), тесты и документация (Issue #40, PR #41).

## Блокеры

- Блокеров для разработки нет.
- Production readiness (caveats, не блокеры): заменить mock provider в `/etc/opencode/opencode.json`
  на реального доверенного провайдера с неизменным 10-rule baseline; решить, включать ли
  `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled); решить судьбу/ротацию
  тестового бот-токена и credentials (секреты не печатать/не коммитить); передеплоить текущий main
  (Phase 3.1–3.4a) на целевой хост и повторить live smoke/form+permission/context проверки с mock
  provider, затем с реальным провайдером.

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
