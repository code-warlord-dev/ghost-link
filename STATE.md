# STATE — GhostLink

Обновлено: 2026-12-29
Текущий этап: Phase 2.4 завершён (2026-12-29: safe Markdown→HTML форматирование финальных
ответов с plain fallback, UTF-16-aware splitting с сохранением code fences, `sendDocument` для
ответов >12 000 UTF-16 единиц с chunked fallback); следующий — Phase 3.1 (permission confirmations:
one-time TTL кнопки, полная команда/`save[0]`, `reject` очищает siblings, stale keyboard cleanup).
Статус проекта: pre-alpha; Cargo workspace, fail-fast TOML-конфигурация, редактируемое логирование,
deploy-шаблоны sandbox/OpenCode/systemd, проверка baseline permissions в bubblewrap, pure ingress
filter/парсинг команд включая `/cancel` (`/stop`), token-safe Telegram Bot API клиент с inline
keyboard, `answerCallbackQuery`, formatted message и multipart `sendDocument`, SQLite schema v3
(`inbox`, `chat_state`, `runs`, `pending_actions`, `queued_prompts`) с миграциями, single-instance
lock, long-polling runtime, OpenCode HTTP/SSE адаптер и диалог с busy-кнопками, локальной очередью,
`/cancel`, reconnect/reconcile и formatted output/документами готовы (mock-tested); streaming
(draft), outbox и permission/form confirmations ещё не реализованы. Gate G1 закрыт, Phase 1
завершён (включая live-run Phase 1.3 с реальным тестовым токеном и mock OpenCode); production
caveats сохраняются.

## Сейчас

- Phase 2.4 завершён (2026-12-29): Telegram output formatting, splitting и document delivery
  реализованы и покрыты loopback mock-тестами.
  - `ghost-linkd::format`: pure `markdown_to_telegram_html` (безопасный Telegram HTML subset:
    `<b>`, `<i>`, `<code>`, `<pre><code class="language-...">`/`<pre>`, `<a href>` только
    `http`/`https`, `<blockquote>`; экранирование текста и атрибутов, language label
    `[A-Za-z0-9_+.#-]`, raw HTML экранируется, images → alt text, tables/footnotes generic; без
    MarkdownV2) и `split_for_telegram(text, max_units)` (UTF-16 units, безопасный бюджет 4000,
    приоритет blank-line/line/space/hard, scalar-safe, CRLF→LF; code fences закрываются и
    переоткрываются с языком и overhead внутри бюджета, длинные строки/языки и unclosed fence
    поддержаны).
  - `ghost-link-tg`: `reqwest` feature `multipart`; `send_formatted_message(chat_id, text,
    parse_mode)` (JSON `parse_mode`, валидация non-empty/≤32 bytes) и `send_document(chat_id,
    filename, bytes, caption, parse_mode)` (multipart `sendDocument`, simple filename ≤255 bytes
    без separators/control, непустой payload ≤50 MiB, caption ≤1024 chars, MIME `.md` →
    `text/markdown`, `.txt` → `text/plain`, иначе octet-stream); ошибки token-safe.
  - `Dialogue::send_assistant_answer`: финальные ответы агента (включая queued prompts) длиннее
    12 000 UTF-16 единиц отправляются как `ghostlink-response.md` с caption-уведомлением; при
    ошибке загрузки — fallback на chunked; иначе chunks ≤4000 units → HTML `parse_mode=HTML`; при
    Telegram 400 parse/entity/tag rejection текущий и оставшиеся chunks идут plain без повтора
    HTML; прочие ошибки пробрасываются и run остаётся активным до reconcile. Контрольные и
    статические ответы остаются plain; контент ответов не логируется и не пишется в БД.
  - Тесты: 290 тестов + 1 doctest (core 35, opencode 57, store 24, tg 24, ghost-linkd 141 unit +
    9 CLI; новые: tg formatted/multipart/validation 5, format 12, dialogue delivery/fallback 8).
    Реальная сеть/секреты не использовались; `deny.toml` не менялся; новые зависимости:
    `pulldown-cmark` 0.13.6 (MIT) и `reqwest` feature `multipart` (+ `mime`, `mime_guess`,
    `unicase`).
  - Ограничения Phase 2.4: форматтер поддерживает только Telegram HTML subset (таблицы, картинки
    и strikethrough деградируют в текст; MarkdownV2 не используется); HTML rejection fallback идёт
    без повтора HTML, но при частичной ошибке chunked-доставки reconcile может повторить
    информационные chunks (outbox — Phase 4); streaming drafts ещё не реализованы; live stack на
    целевом хосте не передеплоен на Phase 2.4 (и на Phase 2.3c — остаётся сборка из main
    `a7d4073`, Phase 2.3b), передеплой выполняет оркестратор после merge.
- Phase 2.3c завершён (2026-12-29): busy-session controls, callback routing, local queue и
  `/cancel` (`/stop`) реализованы и покрыты loopback mock-тестами.
  - `ghost-link-tg`: `callback_query` разбирается в `Update::CallbackQuery(CallbackQueryUpdate)`
    (`callback_query_id`, `from_id`, `chat_id`, `message_id`, `chat_kind`, `data`; отсутствие `id`
    безопасно становится `Unsupported`, отсутствие `from` доходит до ingress как `None` и
    отклоняется); добавлены `send_message_with_keyboard` (`InlineButton`, сериализация
    `reply_markup.inline_keyboard`, проверка `callback_data` 1–64 байта, `InvalidRequest` без
    токена) и `answer_callback_query` (ожидает boolean `true`); `setMyCommands` включает `/cancel`;
    ошибки и `Debug` не раскрывают токен.
  - `ghost-link-core::ingress`: независимый `admit_callback` (сначала numeric `from.id` allowlist,
    затем private chat + `chat_id`, затем компактные данные `q:<key>`/`x:<key>` с ключом 16–32
    lowercase hex, максимум 64 байта); `CallbackAction` (`Queue`, `InterruptAndSend`) с builder/
    parser; `AcceptedCallback` с redacted `Debug`; `Command::Cancel` парсит `/cancel` и `/stop`
    (опциональный `@botname`, без аргументов), `as_str()` возвращает `/cancel`.
  - `ghost-link-store` schema v3 (`SCHEMA_VERSION = 3`): миграции v1/v2→v3 на месте сохраняют
    существующие строки. `pending_actions` хранит короткий ключ, `kind` (`busy_choice`),
    `chat_id`, `from_id`, `session_id`, `prompt_text`, `created_at`, `expires_at`, `consumed_at`;
    `take_pending_action` атомарно потребляет ровно один раз только подходящие `from_id`+`chat_id`,
    не истёкшие (`expires_at > now`), помечает `consumed_at`; чужой пользователь/чат/повторный
    клик получают `NotFoundOrUnauthorized` без мутации, истёкшая запись — `Expired` без
    потребления. `queued_prompts` — локальная очередь на сессию с `priority DESC, id ASC`,
    зарезервированным `msg_<uuid>` client id, атомарным `dequeue_next_prompt` (claim + delete),
    `clear_queued_prompts`, `count`/`list`; `Debug` редактирует key/prompt text.
  - `ghost-linkd`: `Dialogue::new` принимает `confirmation_ttl_secs` из
    `timeouts.confirmation_ttl_secs`. Busy plain text не создаёт второй run и не вызывает prompt:
    сохраняется pending action с TTL и отправляется сообщение с inline-кнопками Queue /
    Interrupt and send (`q:<key>` / `x:<key>`); при ошибке отправки pending остаётся до истечения
    TTL, inbox ведёт себя как раньше (`dispatching`). Poller отклоняет невалидные callbacks
    молча (без ответа/записи), принятые передаёт в `Dialogue::handle_callback` и только затем
    сдвигает offset; в `inbox` callbacks не пишутся — одноразовая атомарная проверка pending
    action является их защитой от повторного выполнения. Queue ставит prompt с priority 0,
    Interrupt-and-send — с priority 1 и вызывает OpenCode `interrupt(session, false)`; старый run
    закрывается только по SSE `session.execution.*`/reconcile, после чего следующий queued prompt
    атомарно извлекается и отправляется ровно один раз с `delivery: queue`, `resume: true`.
    Ошибка prompt API для queued prompt помечает run `failed`, уведомляет пользователя, не
    повторяет prompt и останавливает цепочку, оставляя остаток очереди. `/cancel` (`/stop`) без
    активного run отвечает без backend-вызова; при активном — запрашивает interrupt, при успехе
    очищает очередь и отвечает, при ошибке оставляет run и очередь без изменений; `Aborted`
    выставляется только после подтверждения события/reconcile. `answerCallbackQuery` best-effort,
    ошибки логируются без секретов/ключей; help и команды обновлены.
  - Тесты: 265 тестов + 1 doctest (core 35, opencode 57, store 24, tg 19, ghost-linkd 121 unit +
    9 CLI): callback admission/форматы/команды, schema v1/v2→v3, pending TTL/one-time/wrong-user/
    expired, очередь priority/FIFO/изоляция/clear, mock Telegram/OpenCode с busy-кнопками, Queue и
    Interrupt-and-send сценариями, double-click/redelivery, expired/wrong/unknown/group callbacks,
    `/cancel` и `/stop` (успех/no-op/ошибка interrupt), конкурентная финализация SSE+reconcile без
    двойного старта/доставки, продолжение очереди после reconcile, остановка цепочки при ошибке
    queued prompt. Реальная сеть/секреты не использовались; новых зависимостей нет, `deny.toml` не
    менялся.
  - Ограничения Phase 2.3c: `pending_actions` потребляется до постановки/отправки prompt —
    узкое crash-окно может потерять действие, но не дублирует его; outbox/повторная доставка
    сообщений ещё впереди, ошибка `sendMessage` оставляет inbox в `dispatching`, а ошибка
    доставки финального ответа оставляет run активным до reconcile; старые inline-кнопки остаются
    видимыми до нажатия/TTL (повтор отклоняется сервером); при ошибке queued prompt остаток
    очереди не стартует автоматически; события `permission.asked`/form и native
    `stopped_message_generation` пока не обрабатываются; `/status` не показывает pending
    confirmations/project/model; `/project` ещё не реализован (используется первый проект из
    `[projects]`). Live stack на целевом хосте всё ещё работает на бинаре из main `a7d4073`
    (Phase 2.3b) и не передеплоен на Phase 2.3c/2.4 — передеплой выполняет оркестратор после merge.
- Phase 1 завершён и Gate G1 закрыт (2026-12-29): целевой хост проверен (отдельные OS-пользователи
  `agent`/`ghostlink`, ACL, исправленный `opencode.service` с `XDG_CONFIG_HOME=/etc`,
  `LoadCredential=`, baseline permissions и live tool-calls, rollback/cleanup); Phase 1.3 live-run
  с реальным тестовым токеном и mock OpenCode пройден (`/start`, `/new`, `/status`, plain prompt →
  mock reply; `ghost-linkd` active, `NRestarts=0`, секреты не логировались). Доказательства:
  `docs/isolation/2026-12-29-target-host-verification.md`.
- Phase 2.3a/b завершены ранее (2026-12-29): pure run state machine, schema v2 (`chat_state`,
  `runs`, partial unique index), OpenCode read methods, credentials/OpenCode client, `/new`,
  plain-text prompts, `/status`, SSE reconnect/backoff+jitter/reconcile, финальные ответы чанками
  ≤4096 символов; подробности в `CHANGELOG.md`. Phase 2.1/2.2 завершены ранее (Telegram polling/
  inbox/lock, token-safe Bot API; OpenCode HTTP/SSE адаптер).
- Production readiness caveats (не блокеры разработки): заменить mock provider в
  `/etc/opencode/opencode.json` на реального доверенного провайдера с неизменным 10-rule baseline;
  решить, включать ли `ghost-linkd.service`/`opencode.service` при загрузке (сейчас disabled);
  решить судьбу/ротацию тестового бот-токена и credentials (секреты не печатать/не коммитить);
  затем повторить live smoke с реальным провайдером.

## Последний значимый шаг

- 2026-12-29 — Phase 2.4: безопасное Markdown→HTML форматирование, UTF-16-aware splitting с
  сохранением code fences, `sendDocument` для длинных ответов с plain/chunked fallback, тесты и
  документация ([Issue #36](https://github.com/code-warlord-dev/ghost-link/issues/36),
  [PR #37](https://github.com/code-warlord-dev/ghost-link/pull/37)).

## Блокеры

- Блокеров для разработки нет.
- Production readiness (caveats, не блокеры): см. выше — mock provider, disabled units, судьба
  тестовых credentials, live redeploy текущего main на целевой хост после merge Phase 2.4.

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
