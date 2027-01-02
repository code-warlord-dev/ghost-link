Обновлено: 2027-01-02
Текущий этап: Issue #136 — full-session conversation mirror в Telegram для любой bound-сессии в
обоих режимах `pult` и `bridge` (ADR-0008) плюс безусловный Telegram-origin marker
`└─ Отправлено из Telegram` в обоих режимах. Работа идёт в ветке
`feat/136-full-session-mirror` от main `2c0db43` (docs(isolation) #135). Реализация и тесты в
репозитории; host deploy ожидает owner local-admin window. Следующий этап — P1.8 security gate
(I1–I15), который обязан включить расширенный review полного mirror (assistant mirror, pult
active semantics, origin/pagination, marker/echo edges), затем P2.1–P2.3. Статус проекта:
pre-alpha. Целевой хост остаётся на P1.7 release `d1f1e43`/schema v10:
`ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active на loopback
`127.0.0.1:4096`, owner local `ghostlink-telegram-bridge.service` inactive+disabled, legacy
user-local OpenCode на порту `49374` остановлен/decommissioned, owner TUI wrapper вне
репозитория направлен на system server `4096`. P1.5/P1.6 manual smoke завершены в P1.7 pilot
(историческое user-only mirror поведение до ADR-0008). Voice disabled/отложен (без `[voice]`),
модель `opencode-go/deepseek-v4.1-flash` не менялась, `--auto` и hardening не менялись.
P1.8 security gate и P2.1–P2.3 ещё впереди; optional Phase 5 остаётся optional/not implemented.
Multi-backend — backlog only, без реализации и без принятого ADR.

## Сейчас

- Текущий шаг — Issue #136 (`feat/136-full-session-mirror`, base main `2c0db43`):
  full-session mirror в обоих режимах `pult`/`bridge` при bound trusted session (disabled только
  без сессии; paused semantics сохранены); selection `type=user` + `type=assistant`, свежий
  bootstrap по новейшему user/assistant без истории, существующие `bridge_cursors` schema v10
  без миграции; user text/images с прежними bounds/валидацией/подписью; finalized assistant
  text через `assistant_text()` с отдельной подписью, partial без `finish` блокирует cursor до
  финализации; origin dedupe по ближайшему предыдущему user (Telegram-origin run assistant
  entries пропускаются, final answer идёт один раз через durable outbox) с bounded OpenCode
  pagination (≤4 message pages + ≤4 older origin-lookup pages по той же unfiltered cursor
  chain, cursor-страницы без order и с тем же optional type, только user nodes; unknown origin
  fail-safe skip); безусловный transient marker `└─ Отправлено из Telegram` в обоих режимах для
  text/image/album/PDF/voice/queued/stale dispatch; docs/ADR-0008, security/architecture/
  configuration/runbook/README/roadmap/isolation/backlog и тесты обновлены. Без изменений
  schema/config/model/voice/hardening; host deploy ожидает owner local-admin window; P1.8
  остаётся pending и должен включить расширенный mirror security review.
- Хост сейчас: `ghost-linkd.service` enabled+active sole poller; `opencode.service` enabled+active
  на loopback `127.0.0.1:4096`; owner local `ghostlink-telegram-bridge.service` inactive+disabled;
  legacy user-local OpenCode на `49374` остановлен/decommissioned; owner local wrapper (вне
  репозитория) направляет `opencode` TUI владельца на system server `4096` с owner-only
  credential (`0600`); owner TUI-сессия мигрирована на system server, Telegram `/resume` привязал
  приватный чат к той же сессии (switch marker + Resumed), режим по умолчанию `pult`.
- P1.5/P1.6 manual smoke завершены в P1.7 pilot; отчёт и детали — в
  `docs/isolation/2027-01-02-p17-cutover-reboot.md`. P1.8 security gate (I1–I15, включая
  расширенный full-session mirror review) и P2.1–P2.3 pending; voice disabled/отложен, модель и
  10-rule OpenCode baseline не менялись, hardening не ослаблен; полная production readiness не
  заявлена.
- Fallback caveat: owner-local fallback script (вне репозитория, disabled/no autostart)
  обновлён по ADR-0007 §8 и проверен, но его собственный OpenCode service/session config всё ещё
  указывает на остановленный legacy local port; перед использованием fallback его нужно
  перенаправить на `4096` либо вывести из эксплуатации. Пока fallback не исправлен — держать
  основной `ghost-linkd` active.
- Ранее — Issue #135 / #134: docs-only P1.7 operational report
  `docs/isolation/2027-01-02-p17-cutover-reboot.md` и синхронизация статус-документов (main
  `2c0db43`). Отчёт фиксирует sanitized evidence: release из main `d1f1e43` (SHA256
  `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`), миграцию schema v9→v10,
  проверенный pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`, root-only backups
  `/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`), успешный `--check-config` как
  `ghostlink`, pilot/cutover/fallback/reboot smoke и rollback readiness (destructive rollback
  rehearsal в production не выполнялся).
- Хост сейчас: `ghost-linkd.service` enabled+active sole poller; `opencode.service` enabled+active
  на loopback `127.0.0.1:4096`; owner local `ghostlink-telegram-bridge.service` inactive+disabled;
  legacy user-local OpenCode на `49374` остановлен/decommissioned; owner local wrapper (вне
  репозитория) направляет `opencode` TUI владельца на system server `4096` с owner-only
  credential (`0600`); owner TUI-сессия мигрирована на system server, Telegram `/resume` привязал
  приватный чат к той же сессии (switch marker + Resumed), режим по умолчанию `pult`.
- P1.5/P1.6 manual smoke завершены в P1.7 pilot; отчёт и детали — в
  `docs/isolation/2027-01-02-p17-cutover-reboot.md`. P1.8 security gate (I1–I15) и P2.1–P2.3
  pending; voice disabled/отложен, модель и 10-rule OpenCode baseline не менялись, hardening не
  ослаблен; полная production readiness не заявлена.
- Fallback caveat: owner-local fallback script (вне репозитория, disabled/no autostart)
  обновлён по ADR-0007 §8 и проверен, но его собственный OpenCode service/session config всё ещё
  указывает на остановленный legacy local port; перед использованием fallback его нужно
  перенаправить на `4096` либо вывести из эксплуатации. Пока fallback не исправлен — держать
  основной `ghost-linkd` active.
- Ранее — P1.7 host execution (2027-01-02): deploy release из main `d1f1e43`, schema v9→v10,
  pilot manual smoke (`/status` default `pult`, `/new`, aliases, `/resume`, `/mode`, synthetic
  `PILOT_OK` via durable outbox, bounded reverse mirror with signature, switch markers, schema/v10
  and legacy attachment decode checks, metadata rows 7/base64-data-URL 0, active runs 0, outbox
  pending/sending 0), cutover, fallback safeguards/smoke (Issue #132), owner TUI wrapper routing
  to `4096` (Issue #133), reboot health checks all PASS; sanitized report
  `docs/isolation/2027-01-02-p17-cutover-reboot.md`.

- Ранее — Issue #128 (`chore/128-p1-7-prep`, base main `4eec820`, repository-side P1.7
  readiness, PR #130 смержен в main `f38e79f`) — добавлены явный `--mode {hybrid,cutover}` в
  `scripts/health-check.py` (default `hybrid` без изменения существующего поведения/check names/
  statuses/details/JSON; `cutover`: `opencode_service`, `ghost_linkd_service`,
  `bridge_service` inactive+disabled, `single_poller` sole poller/конфликт/fallback WARN, safe
  user-bus SKIP, `--skip-systemd`/`--skip-bridge`, DB schema 10/`--expected-schema 9`, статические
  детали, invalid mode exit 2), тесты cutover в `tests/test_health_check.py` (50 tests OK), и
  runbook раздел P1.7 cutover/reboot smoke/fallback safeguards/rollback с командами и проверками;
  обновлены README/configuration/isolation/roadmap/ADR-0007/STATE/NEXT/CHANGELOG. Код daemon,
  config, units, schema, model, local bridge и host не менялись; host/systemd/config/DB/sudo/
  cutover/fallback script update не выполнялись — это только repository readiness. PR #130
  смержен в main `f38e79f`.

- Ранее — Issue #102 (`docs/102-p0-1-media-report`, docs-only P0.1 media deploy/live report, PR
  #127 смержен в main `4eec820`) — опубликован санитизированный отчёт
  `docs/isolation/2027-01-02-media-albums-pdf-live.md` (release `f5d64a4`/schema v9; albums/PDF
  live-verified, voice disabled/отложен) и синхронизированы ссылки/статусы в docs/STATE/NEXT/
  CHANGELOG; кода/config/units/scripts/host не менялось.

- Ранее — Issue #125 (`feat/125-aliases-markers`, P1.6 session aliases and durable switch
  markers, PR #126 смержен в main `c957b0c`) — реализованы строгий
  `/alias`/`/aliases`/`/unalias` parsing и `/resume <alias|session-id>` разрешение с exact
  trusted-project валидацией до save/resolve, alias/short labels в `/sessions`/`/status`/`/help`,
  и один plain-text switch marker через durable outbox на успешные `/project`/`/resume`/`/new`/
  auto-session/actual `/mode` события; alias CRUD/list маркеров не дают, marker не попадает в
  prompt/model/queued/pending/inbox/logs content, terminal outbox scrub сохранён. Добавлены
  тесты parser/menu/help/classifier/dialogue/outbox/poller/log leak и обновлены существующие
  assertions; обновлены architecture §5.19/§5.17/§5.16/§6/table, configuration, runbook с manual
  checklist, security additional limits/threat row (I1–I15 preserved, no new invariant),
  isolation, roadmap, README, STATE/NEXT/CHANGELOG. SQLite schema не менялась (v10; используются
  существующие `session_aliases` metadata APIs), модель/units/host/deploy/voice не затронуты;
  ADR-0007 не менялся; на тот момент хост оставался `f5d64a4`/schema v9, P1.5 manual smoke был
  pending deploy (историческая запись; позже выполнен в P1.7 pilot).

- Ранее — Issue #123 (`feat/123-reverse-mirror`, P1.5 bounded reverse TUI→Telegram mirror,
  PR #124 смержен в main `6583ac5`) — реализованы `[bridge]` config
  (defaults/bounds/instance_label validation/safe summary/Debug), OpenCode `files`/`archived`
  parse и redacted `Debug`, Telegram `send_photo`, `ghost-linkd::mirror` worker/control,
  session-aware cursors/bootstrap/resume/reset, bounded text/image mirroring with HTML escape/
  chunking/signature/`instance_label`/caption budget, echo/assistant skip, exact project/session
  availability pause/resume hooks, backoff/concurrency/shutdown, live `/status`/`/help` states
  (`Mirror: disabled|active|paused: session unavailable`), daemon composition, tests and docs
  (architecture/configuration/runbook + manual smoke checklist/security/isolation/roadmap/README/
  example config/STATE/NEXT/CHANGELOG). SQLite schema не менялась (v10; используются существующие
  `chat_settings`/`bridge_cursors` metadata APIs), запись mirror payload в SQLite/outbox
  отсутствует, модель/units/host/deploy/voice не затронуты; ADR-0007 не менялся; PR #124
  смержен в main `6583ac5`; на тот момент хост оставался `f5d64a4`/schema v9, P1.5 manual smoke
  был pending deploy (историческая запись; позже выполнен в P1.7 pilot).

- Ранее — Issue #121 (`feat/121-bridge-mode`, P1.4 pult/bridge modes and Telegram prompt marker,
  PR #122 смержен в main `0a3cf7e`) — реализованы строгий `/mode` и `ModeArg` в core, menu
  `/mode`, pult/bridge routing в `ghost-linkd`: команды в обоих режимах, bridge без bound
  session static `/resume`/`/new` без download/backend/session/run/queue, bridge с bound session
  через существующий pipeline с транзиентным plain-text маркером `└─ Отправлено из Telegram` в
  конце text/image/album/PDF/voice prompt (ровно один раз, не в SQLite/logs с контентом,
  mode-at-dispatch для queued/stale/busy, pult без маркера), durable outbox/perms/forms как
  pult, `/status`/`/help` с Mode/Project/Session и mirror state (тогда placeholder
  `MirrorState::placeholder` с not-started state, заменён P1.5 на live disabled/active/paused),
  `Mode: pult.`/`Mode: bridge.` static подтверждение, смена режима во время active run без
  смены binding/истории. Тесты и docs обновлены; SQLite schema не менялась (v10); reverse
  mirror/P1.5, aliases/P1.6, cutover/P1.7, model/host/deploy/config/units не затронуты; на тот
  момент хост оставался `f5d64a4`/schema v9 (историческая запись; позже выполнен P1.7).

- Ранее — Issue #119 (`feat/119-command-menu-lifecycle`, P1.3 scoped command-menu lifecycle, PR
  #120 смержен в main `60c92a1`) — добавлены scoped `setMyCommands`/`deleteMyCommands` в
  `ghost-link-tg`, `ghost-linkd::menu` helpers с bounded 5 с best-effort sync/clear и static
  логами, startup scoped menu только для allowlisted owner chats, graceful shutdown clear до
  `clean_shutdown=1`/exit 0, тесты и docs; на тот момент fallback clear оставался P1.7, хост —
  `f5d64a4`/schema v9 (историческая запись; позже выполнен P1.7).

- Ранее — Issue #117 (`feat/117-rate-limits`, P1.2 ingress rate limits/I15, PR #118 смержен в main
  `7643024`) — добавлены optional `[rate_limits]` config и fail-fast validation/safe summary,
  memory-only `ratelimit.rs` (bounded buckets/reservations/warnings, continuous refill, fake clock
  injection, disabled bypass, reset on restart), интеграция в poller после admission/duplicate до
  inbox/parse/backend/actions с silent callback drops, independent Emergency `/cancel`/`/stop`
  bucket, album one-token reservation и best-effort static warning, тесты и
  docs/security I15/architecture/configuration/runbook/isolation/README/STATE/NEXT/CHANGELOG.
  SQLite schema не менялась; bridge/menu/aliases/mirror/cutover, model defaults,
  host/deploy/config/units не затронуты; на тот момент хост оставался `f5d64a4`/schema v9
  (историческая запись; позже выполнен P1.7).

- Ранее — Issue #109 (`feat/109-schema-v10`, P1.1 schema v10, PR #112 смержен в main `51a4884`) —
  добавлены schema v10 таблицы `chat_settings`, `session_aliases`, `bridge_cursors`, store APIs
  режимов/алиасов/курсоров с валидацией и защитой от corrupt metadata, обязательный verified
  pre-v10 backup для файловых миграций, транзакционная v9→v10 миграция с `integrity_check`/
  `quick_check`/row counts/legacy `attachment_json` decode проверками и rollback, обновлён
  `scripts/health-check.py` (default expected schema 10, `--expected-schema 9` для rollback/
  transition, проверка наличия таблиц v10 при expected >= 10), тесты store/health-check и
  docs/STATE/NEXT/CHANGELOG. daemon команды/режимы/зеркало/rate-limit/menu, config/units/scripts
  кроме health-check, model настройки и host/deploy не менялись; хост остаётся
  `f5d64a4`/schema v9 до deploy.

- Ранее — Issue #107 (`fix/107-flaky-sse-reconnect`, P0.3, PR #108 смержен в main `c5010c3`) —
  устранена flaky-гонка в SSE reconnect тесте: `wait_for` ждёт `GET /api/session/active`
  первого reconcile до перевода mock backend в завершённое состояние; production
  SSE/reconcile/outbox не менялись; тест по-прежнему проверяет 1 prompt, 2 event stream
  connections, 1 messages fetch и одну доставку final answer.

- Ранее — Issue #105 (`docs/105-adr-single-poller`, docs-only, PR #106 смержен в main
  `379287c`) — добавлен `docs/adr/0007-single-poller-and-bridge-absorption.md`
  (Status Accepted, 2027-01-02) с решением single-poller архитектуры и поглощения локального
  TUI-моста; обновлены `docs/adr/README.md` (next ADR 0008), STATE/NEXT/CHANGELOG; код/config/
  units/scripts/host не менялись.

- Ранее — Issue #103 (`docs/103-agents-model-switch-ban`, PR #104 смержен в main `56ca024`) —
  docs-only: в `AGENTS.md` добавлен жёсткий запрет на смену моделей без явного предварительного
  разрешения владельца (во всех местах, включая OpenCode TUI/конфиг, GhostLink `/model`/`/variant`/
  `[voice] transcription_model`, конфиги, CLI/API, локальный TUI-мост, тесты/пробы и
  defaults/fallback); обновлены STATE/NEXT/CHANGELOG; код/config/units/scripts/host не менялись.

- P0.1 deploy/live verification media-релиза выполнен на целевом хосте для release `f5d64a4`
  (schema v9): albums и PDF live-verified (альбом из 2 изображений; PDF 622 байта, извлечено
  47 символов; outbox delivered); `pdftotext` 26.12.0 проверен как `ghostlink` под service
  hardening; voice live gate не завершён и отложен владельцем — временная проба failed (HTTP
  404, затем empty/transient timeout), конфиг возвращён к pre-media без `[voice]` (`640
  root:ghostlink`, `voice_enabled=false`), voice disabled, локальный TUI bridge восстановлен
  active; `opencode.service` enabled+active, `ghost-linkd.service` disabled/inactive. Детальный
  отчёт: `docs/isolation/2027-01-02-media-albums-pdf-live.md` (Issue #102, docs-only PR).

- Предыдущий шаг — Issue #95 (`feat/95-voice-messages`, PR #98 смержен в main `f5d64a4`) —
  opt-in voice messages с bounded транскрибацией через экспериментальный OpenCode endpoint
  по ADR-0006: config/core/tg/store/opencode/daemon реализация и тесты (664 tests), schema v9
  без миграции с backward-compatible v2 `attachment_json` voice metadata, security I13/I14 и
  docs обновлены; voice disabled by default, host/deploy/config/units/local bridge не
  затронуты, voice не live-verified и production не enabled.

- Предыдущий шаг — Issue #94 (`feat/94-pdf-documents`, PR #97 смержен в main `1ef394a`) —
  single PDF documents с bounded local `pdftotext` extraction по ADR-0006: core/tg/store/daemon
  реализация и тесты (628 tests), schema v9 без миграции с backward-compatible v2
  `attachment_json` PDF metadata, security I13 обновлён; host/deploy/config/units/voice/local
  bridge не затронуты, PDF на хосте не live-verified, `poppler-utils` не устанавливался.

- Предыдущий шаг — Issue #93 (`feat/93-multi-image-albums`, PR #96 смержен в main `1a1650f`) —
  multi-image albums по ADR-0006: core/tg/store/opencode/daemon реализация и тесты (593 tests),
  schema v9 без миграции с backward-compatible `attachment_json` v2 list, документация и
  security I13 обновлены; host/deploy/config/PDF/voice не затронуты.

- Предыдущий шаг — Issue #88 (`docs/88-media-spike`, spike PR #90 смержен в main `a0bdad6`):
  опубликован отчёт `docs/spikes/2026-12-31-opencode-media-attachments/README.md` и 15
  санитизированных фикстур; подтверждено, что OpenCode 2.7.0 принимает упорядоченный `files`
  (до 50 файлов в пробе, decoded limit 20 971 520 байт), не имеет count limit, не извлекает PDF
  и не доставляет prompt audio в OpenAI-compatible chat-completions, а экспериментальный
  `POST /api/experimental/generate/transcription` требует явно настроенной модели и не
  валидирует magic. Код/config/host не менялись; отчёт использован для ADR-0006.

- Ранее — Issue #87 (`feat/87-hybrid-health-check`, PR #89 смержен в main `e8be5f4`):
  read-only `scripts/health-check.py` (Python 3 stdlib, без sudo/мутаций; systemd/hybrid
  single-poller проверки, OpenCode loopback `/api/info` → HTTP 401 JSON, optional `mode=ro`
  SQLite checks), stdlib-тесты `tests/test_health_check.py`, runbook и отчёт
  `docs/isolation/2026-12-31-hybrid-health-check.md`; на целевом хосте owner read-only проверка
  прошла 5/5 PASS (exit 0), privileged read-only DB check из local admin контекста прошёл
  (exit 0: schema 9, `quick_check` ok, `clean_shutdown` consistent, active runs 0, outbox
  pending/sending 0, attachment metadata rows 1 / base64-data URL patterns 0; SQLite только
  `mode=ro`, без записи в БД и изменений host state).

- Предыдущий шаг — Issue #85 (`docs/85-image-live`, docs-only PR): зафиксирован выполненный
  2026-12-31 деплой Issue #33 (`ghost-linkd` из main `4b5f4a1`, SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; schema v9, миграция v8→v9
  с сохранением строк; backups `ghost-linkd.pre-4b5f4a1` и `ghost-link.db.pre-v9`), обновление
  локального TUI bridge владельца (вне репозитория) для изображений в обе стороны и
  live-проверка GhostLink bot с реальным OpenCode Go provider (фото → OpenCode → ответ через
  durable outbox; permission Once; metadata-only DB; 0 base64/data URL в journal), а также
  актуализация docs/STATE/NEXT/CHANGELOG. Отчёт:
  `docs/isolation/2026-12-31-image-attachments-live.md`. Финальное состояние:
  `opencode.service` enabled+active (health 401), `ghost-linkd.service` disabled+inactive (hybrid
  manual), локальный bridge active; schema v9. Ограничения: одно изображение на сообщение,
  ≤10 MiB, только JPEG/PNG/WebP, без albums/voice/PDF/других документов и без outbound bot
  images; bridge TUI→Telegram до 4 изображений. Следующие шаги: `NEXT.md` —
  maintenance/hybrid post-change verification, optional scope только через Issue/ADR (Phase 5
  Cloudflare heartbeat optional/not implemented), backlog/follow-ups Issue #33 без scope creep;
  обязательной незавершённой работы по изображениям нет. Изменены только docs/STATE/NEXT/
  CHANGELOG; Rust-код, unit templates, scripts, credentials, локальный bridge и host state не
  менялись.

- Предыдущий шаг — Issue #82 (`docs/82-success-exit-verified`, docs-only PR): зафиксировано
  выполненное на целевом хосте обновление установленного `/etc/systemd/system/opencode.service`
  с `SuccessExitStatus=143` (root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`); `systemd-analyze verify` прошёл,
  `systemctl stop opencode.service` завершился `inactive`/`Result=success`/`ExecMainStatus=143`
  (чисто, без `failed`/`reset-failed`), `systemctl start opencode.service` вернул `active`/
  `Result=success` с сохранением `enabled`, unauthenticated `http://127.0.0.1:4096/api/info`
  вернул HTTP 401 (health/auth intact). Итоговые состояния: `opencode.service` active+enabled,
  `ghost-linkd.service` inactive+disabled (hybrid manual), локальный Telegram TUI bridge
  владельца active; hardening не ослаблен. Политика `systemd-inhibit` остаётся принятым honest
  denial (`exit_code=Some(1)`, без sleep lock, runs не затронуты), без широкого
  polkit-исключения; опциональное будущее узкое polkit-изменение потребует security review +
  live verification. Issue #80 follow-ups закрыты полностью (включая host unit apply/verify);
  Issue #33 (входящие image attachments в `ghost-linkd` + локальный TUI bridge владельца) был
  приоритизирован на тот момент, а позже в тот же день завершён, задеплоен и live-verified на
  `4b5f4a1`/schema v9 (см. выше); optional/backlog без scope creep; Phase 5 Cloudflare heartbeat
  остаётся optional/not implemented. Изменены только docs/STATE/NEXT/CHANGELOG; Rust-код, unit
  templates, тесты, скрипты, credentials, локальный bridge и host state не менялись.

- Final production validation и `ProtectHome` fix выполнены на целевом хосте 2026-12-31 (Issue #78,
  PR #79, main `ac8570f`): установлен release `ghost-linkd` из main
  `53d9304` (SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; root-only
  backup прежнего binary `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`). `ProtectHome=true`
  скрывал trusted project paths под `/home` (`project <name> path must be an existing directory`);
  `BindReadOnlyPaths` для shared projects root под `/home` (и родителя) не помог; установленный
  unit переключён на `ProtectHome=read-only` без bind-строк (остальные hardening-строки без
  изменений, `/home` non-writable, OS permissions/ACLs защищают owner home/SSH/non-trusted файлы;
  только `x` traversal для `ghostlink`; backup
  `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`), repo template
  синхронизирован. `systemd-analyze verify`, `--check-config` как `ghostlink` и старт с 8
  проектами прошли. Реальная валидация: `/help` содержит `/variant <name>`,
  `/projects` показывает 8 trusted projects, выбран реальный trusted project/создана новая сессия,
  `/models` вернул 42 модели включая `opencode-go/deepseek-v4.1-flash`; `/variant max`/`turbo`/
  `default` и `/model opencode-go/deepseek-v4.1-flash#high` обновили `/status` как ожидается;
  synthetic prompt `GHOSTLINK_REAL_OK` и permission Once flow для
  `printf 'ghostlink-real-permission-ok\n'` прошли с outbox delivery (`attempts=1`);
  `systemd-inhibit` остался honestly denied (`exit_code=Some(1)`, без sleep lock, hardening не
  ослаблен). Cleanup: graceful stop `clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted,
  outbox 50 rows all done, `queued_prompts` 0, `quick_check=ok`, schema v8 на тот момент
  (историческая запись; позже в тот же день обновлено до `4b5f4a1`/schema v9, см. выше); целевые
  units `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive, локальный
  bridge active; конфигурация всё ещё OpenCode Go/no mock, 10-rule baseline,
  permissions/credentials не менялись. Отчёт:
  `docs/isolation/2026-12-31-production-validation.md`. Follow-ups: `SuccessExitStatus=143`
  template обновлён в Issue #80 и применён/проверен на целевом хосте 2026-12-31 (Issue #82; см.
  выше), политика `systemd-inhibit` принята как honest denial, hybrid manual `ghost-linkd`;
  Issue #33 завершён, задеплоен и live-verified позже в тот же день (см. выше и
  `docs/isolation/2026-12-31-image-attachments-live.md`); full production readiness не заявлена
  сверх проверенного.

- Model variant control реализован 2026-12-31 (Issue #76, PR #77, main `53d9304`): добавлены
  команда `/variant <name>` (`/variant default` сбрасывает вариант без смены модели) и
  опциональный суффикс `/model provider/model#variant` (`#default` сбрасывает; обычный
  `/model provider/model` сохраняет прежнее поведение); каталог `GET /api/model` парсит
  `variants` толерантно в валидированные дедуплицированные ID с ограничением, неизвестные
  варианты отклоняются безопасным статическим ответом со списком доступных вариантов (или
  сообщением об их отсутствии) без backend-мутации; `set_session_model` вызывается один раз,
  `variant` опускается для default/plain, schema остаётся v8, логи только статические,
  `/status` отображает `#variant`/`#default`; обновлены `/help`, меню команд Telegram, README и
  docs. Изменение вошло в main `53d9304` и задеплоено/провалидировано на целевом хосте 2026-12-31
  (см. `docs/isolation/2026-12-31-production-validation.md`); на тот момент целевой хост работал
  на `53d9304`/schema v8, позже в тот же день обновлён до `4b5f4a1`/schema v9 (см. выше).

- Production configuration применён на целевом хосте 2026-12-31 (Issue #74, PR #75): `/etc/opencode/opencode.json`
  переведён на built-in OpenCode Go provider model `opencode-go/deepseek-v4.1-flash`; mock provider
  удалён; `permissions` — ровно 10-rule baseline из `deploy/opencode/opencode.json` без изменений;
  custom `providers` block отсутствует; root-only backups
  `/var/backups/ghostlink-4/opencode.json.pre-opencode-free` и `opencode.json.pre-go-model`.
  OAuth-credential OpenCode Go экспортирован локально из профиля владельца, кратко staged как
  root-only temp file и импортирован в изолированный `agent` OpenCode data store через
  `opencode auth import --standalone` (без `--standalone` CLI пытается занять порт 49374);
  credential теперь в agent-owned `/var/lib/opencode/data/opencode/opencode.db` (`0600` в
  `/var/lib/opencode` `0700`), `opencode auth list --standalone` как `agent` показывает
  `OpenCode Default stored`, root-only temp export удалён, значения секретов не логировались и не
  коммитились. Реальный provider probe прошёл: `finish=stop`, synthetic `GHOSTLINK_PROBE_OK`,
  временная сессия удалена (204), каталог после импорта содержал 42 модели включая
  `opencode-go/deepseek-v4.1-flash` (ранее `opencode/*-free` возвращал `provider.free-limit` без
  credential). Текущий тестовый бот-токен оставлен без ротации (не логировался/не публиковался).
  Hybrid enablement: `opencode.service` enabled at boot и active (`127.0.0.1:4096`, OpenCode 2.7.0
  health OK); `ghost-linkd.service` disabled и inactive (ручной старт с handoff); локальный
  Telegram TUI bridge владельца active и по умолчанию владеет ботом; unit hardening на этом шаге
  не менялся. Trusted projects: `/etc/ghostlink/ghost-link.toml` (root-only backup
  `/var/backups/ghostlink-4/ghost-link.toml.pre-projects-production`) содержит 8 trusted projects
  (все 7 директорий из корня проектов владельца + существующий test project; имена/пути в
  публичных доках не перечисляются); traversal (`x`) ACLs на общих родительских директориях для
  `agent` и `ghostlink`, рекурсивный `u:agent:rwX` + default ACL на каждой trusted project
  directory, `u:ghostlink:x` на директориях проектов, scoped git `safe.directory` в
  `/var/lib/opencode/.gitconfig`; `ghost-linkd --config /etc/ghostlink/ghost-link.toml
  --check-config` как `ghostlink` прошёл. Известное поведение: `/api/model` для нового project path
  может вернуть 0 до первого session/provider warm-up. Отчёт:
  `docs/isolation/2026-12-31-production-configuration.md`. Затем 2026-12-31 final production
  validation (Issue #78) задеплоила `53d9304`, переключила unit на `ProtectHome=read-only` и
  прошла реальный provider/variant/prompt/permission flow; см. новый bullet выше и
  `docs/isolation/2026-12-31-production-validation.md`. Далее: `systemd-inhibit` политика принята
  как honest denial (Issue #80, hardening не ослаблять, без широкого polkit-исключения);
  `SuccessExitStatus=143` добавлен в шаблон `deploy/systemd/opencode.service` (Issue #80) и
  применён/проверен на целевом хосте 2026-12-31 (Issue #82; backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`); `ghost-linkd` disabled/manual по
  hybrid-дизайну; Issue #33 (image attachments) позже в тот же день завершён, задеплоен и
  live-verified на `4b5f4a1`/schema v9 (см. выше). Full production readiness не заявлена.
  Конфигурация, units и scripts в этом configuration-шаге не менялись (unit fix выполнен в
  финальной валидации).

- Gate G4 live verification завершена 2026-12-31 (Issue #68, PR #69): на целевом хосте с deployed binary
  `03df7c2` (на тот момент; позже обновлён до `4b5f4a1`, затем media release `f5d64a4`/schema v9)/schema v8 и startup journal без WARN/ERROR выполнен interactive owner-driven live
  Telegram smoke (`/status`, `/projects`/`/project`, `/new`, `/models` с известным cold-start
  warm-up, `/model`, `/sessions`, streaming draft + durable outbox final answer, `/cancel`, native
  draft Stop, permission Once/Deny, form option/Cancel, stale confirmation Discard, >24h offline
  gap notice), laptop sleep/wake recovery (MainPID без изменений, `NRestarts=0`, без crash notice,
  `/status` после wake) и live `systemd-inhibit` probe (honest denial `exit_code=Some(1)`, sleep
  lock не удерживался, runs продолжились, hardening не ослаблен; впоследствии принята
  honest-denial политика, Issue #80). Cleanup: graceful stop `clean_shutdown=1`, active runs 0, runs 10 done + 10 aborted, outbox 32
  rows all done, `queued_prompts` 0, `pending_actions`/`pending_forms` только historical/terminal
  rows, `quick_check` ok, schema v8, config `stale_message_secs=300` восстановлен из root-only
  backup; permissions неизменны (state dir `700 ghostlink:ghostlink`, DB `600 ghostlink:ghostlink`,
  token credential `600 root:root`), listeners 4096/14099 закрыты, реальный OpenCode на 49374 не
  тронут, временный стек и mock LLM остановлены, units inactive/disabled, локальный Telegram TUI
  bridge владельца active. Не нажаты live отдельно: stale Send anyway, reconcile и outbox 429
  retries (покрыты automated tests). Отчёт: `docs/isolation/2026-12-31-gate-g4-smoke.md`.

- Live Phase 4 redeploy и Gate G4 technical smoke выполнены 2026-12-30 (Issue #60, main `03df7c2`):
  `ghost-linkd` SHA256 `784cb5dda571e22228457f7c579bff5ee67d3e6b0037ffe8c64763608e987d88`
  установлен в `/usr/local/bin/ghost-linkd` (`root:root`, `0755`), units обновлены из
  `deploy/systemd`, SQLite мигрирована на месте v6→v8 с сохранением строк (`outbox` 0 строк,
  `runtime_state` 2 строки, active runs 0, `quick_check` ok). `Type=notify`/`READY`/watchdog
  startup, `kill -9` restart с outbox crash notice, OpenCode restart SSE reconnect, watchdog
  timeout restart с notice и graceful stop (`clean_shutdown=1`) подтверждены; startup journal
  без WARN/ERROR, permissions/listeners не изменились (loopback 14099 и 4096; реальный
  OpenCode на 49374 не тронут). Временный стек и mock LLM остановлены, units остаются disabled
  at boot; Gate G4 live verification завершена 2026-12-31 (см. выше и
  `docs/isolation/2026-12-31-gate-g4-smoke.md`).

- Phase 4.4 laptop/systemd operations завершён (2026-12-30, Issue #58): реализован и покрыт
  mock/tmp-socket/unit-тестами без реальных systemd/DBus/polkit/сети; schema остаётся v8
  (добавлены только числовые ключи `runtime_state`), инварианты I1/I2/I3/I4/I5/I6/I7/I10/I11/I12
  сохранены, hardening systemd-юнитов не ослаблен, новых крейтов и unsafe-кода нет.
  - `ghost-linkd::notify`: минимальный `sd_notify` через `std::os::unix::net::UnixDatagram`
    (`NOTIFY_SOCKET` filesystem path или Linux abstract `@name`; пусто/не задано — no-op; строгая
    валидация длины/NUL/абсолютного пути/имени, лимит сообщения 4 KiB). `Notifier` отправляет
    `READY=1`, `STOPPING=1`, `WATCHDOG=1`; ошибки логируются один раз на static state/error_kind
    без пути сокета/raw payload и никогда не валят daemon/run. `WATCHDOG_USEC` парсится строго как
    положительное decimal-число микросекунд; `WATCHDOG_PID` при наличии должен совпадать с PID
    процесса; интервал `WATCHDOG_USEC/3` ограничен 1 с–1 ч (20 с для `WatchdogSec=60`), при
    отсутствии env watchdog выключен. `watchdog_loop` шлёт пинги до shutdown; при невалидном/
    чужом env — один static warn и disabled.
  - `ghost-linkd::lifecycle`: `ShutdownHandle`/`ShutdownSignal` на `tokio::sync::watch`
    (клоняемый, cancel-safe `requested()`, trigger для тестов); `wait_for_shutdown_signal` ждёт
    SIGTERM/SIGINT (tokio signal, static warn при ошибке регистрации). `record_daemon_startup`
    читает `runtime_state.clean_shutdown`/`last_started_at`: первый старт (маркера нет) и чистый
    рестарт (`1`) молчат; предыдущий `0` (unclean) ставит по одному static content-free notice
    (`RESTART_AFTER_CRASH_NOTICE`) каждому allowlisted numeric ID как positive private chat через
    `enqueue_outbox_batch` с dedupe `crash-restart:<previous_start>:<chat_id>`, затем строго
    увеличивает `last_started_at` (Unix ms) и пишет `clean_shutdown=0`; enqueue идёт до marker-
    update, поэтому crash-окно не дублирует notice, а падение до marker-update не даёт ложного
    notice. `mark_clean_shutdown` пишет `1`; логи только counts/static status, без ID/текста.
  - `ghost-linkd::inhibit`: `InhibitCommand::systemd()` =
    `systemd-inhibit --what=sleep --who=GhostLink --why=Active OpenCode run --mode=block cat`;
    `SleepInhibitor` держит один child с piped stdin, `/dev/null` stdout/stderr и очищенным env
    (только minimal `PATH`), реагирует на `store.active_runs()` в `InhibitMonitor` (poll 1 с через
    shutdown-signal); idle/shutdown закрывают stdin, ждут exit с bounded grace, при необходимости
    kill+reap; spawn error/early exit логируются static error_kind/exit status один раз и не
    повторяются до следующего idle→active, child не течёт (Drop/Shutdown reap), runs/final delivery
    от inhibitor не зависят. В тестах используются `/bin/cat`, `/bin/false`, `/bin/sh`-скрипты и
    неблокирующие fake-команды; реальный `systemd-inhibit`/polkit не вызывается.
  - `ghost-linkd` main/events/outbox: `run_daemon` после fallible startup-шагов (credentials,
    Telegram, клиенты) вызывает `record_daemon_startup`, будит outbox, стартует outbox worker,
    inhibit monitor, watchdog и poll/event loops с shutdown-signal, затем шлёт `READY=1` и ждёт
    SIGTERM/SIGINT; по сигналу `trigger` + `STOPPING=1`, loops отменяются через `tokio::select!`
    (включая HTTP/SSE/backoff), задачи останавливаются с timeout/abort,
    `Dialogue::shutdown_background_tasks` отменяет streaming draft workers и expiry tasks (плюс
    `Drop` абортит `DraftHandle`), outbox worker останавливается без удаления persisted rows,
    `mark_clean_shutdown` пишет `1`, возвращается
    `Ok(())` → `ExitCode::SUCCESS`; SIGKILL оставляет `0`. `--check-config` и ошибки старта не
    изменены. `EventRuntime::run_loop_with_shutdown` отменяет connect/reconcile/stream/backoff;
    `OutboxWorkerHandle::shutdown` доступен production; `poll_loop` отменяет poll/backoff.
  - `deploy/systemd`: `ghost-linkd.service` — `Type=notify`, `NotifyAccess=main`,
    `WatchdogSec=60`, `TimeoutStartSec=30`, `TimeoutStopSec=20`, сохранены
    `Restart=on-failure`/`RestartSec=5` и все hardening-строки (`LoadCredential=`, `StateDirectory`,
    `UMask`, `NoNewPrivileges`, `Protect*`, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`,
    пустые capabilities); комментарии про watchdog/notify и polkit-нюанс `systemd-inhibit`.
    `opencode.service` остаётся `Type=simple`/`Restart=on-failure` с комментарием, что OpenCode
    2.7.0 не шлёт `sd_notify` (без `WatchdogSec`). `systemd-analyze verify` локально прошёл.
  - Тесты: 508 тестов + 1 doctest (core 46, opencode 80, store 49, tg 35, ghost-linkd 289 unit +
    9 CLI); новые +27 (daemon unit 262→289): notify 9 (state-сообщения, path/abstract парсинг,
    send path+abstract, disabled/лимит, one-time warn без пути/payload, interval bounds,
    `WATCHDOG_USEC`/`WATCHDOG_PID` parsing, watchdog loop+shutdown), lifecycle 9 (shutdown channel,
    allowed-получатели, first start silent, unclean notice/dedupe/delivery/logs, crash-window dedupe,
    clean marker suppress, start timestamp monotonic, graceful sequence `STOPPING=1`+marker),
    inhibit 7 (args contract, spawn-once/idle/respawn, spawn failure/no spam, early exit/static log,
    shutdown/reap без zombie, env cleared/PATH resolution, monitor с active runs и fake script),
    events 1 (cancel reconnect backoff), main 1 (poll_loop cancel during backoff). Валидация: fmt,
    clippy `-D warnings`, workspace tests (повторные прогоны стабильны), check-repo/check-config;
    реальная сеть/секреты/systemd/DBus/polkit/хост не использовались; `deny.toml`/Cargo.lock не
    менялись.
  - Ограничения Phase 4.4: sleep inhibition best-effort — polkit может отклонить
    `systemd-inhibit` под hardened service-пользователем (логируется static warn, не блокирует
    runs; hardening не ослаблять; принятая политика — honest denial, Issue #80); реакция inhibitor в пределах poll-интервала (1 с); watchdog
    рестартует только после настроенного таймаута; crash после marker-update но до `READY=1`
    может дать одно restart notice; `systemd-inhibit` должен быть в `PATH`. Live redeploy
    2026-12-30 подтвердил `systemd-analyze verify`, `Type=notify`/watchdog startup, `kill -9`/
    watchdog restart с outbox notice, OpenCode restart reconnect и graceful stop; live
    sleep/wake и interactive owner-driven live Telegram smoke выполнены 2026-12-31, live
    `systemd-inhibit` под hardened service user честно отклонён (`exit_code=Some(1)`, без sleep
    lock, hardening не ослаблен; политика inhibitor впоследствии принята как honest denial, Issue
    #80). Gate G4 live verification
    завершена 2026-12-31; на тот момент target host на `03df7c2`/schema v8, temporary stack
    stopped, units inactive/disabled; позже 2026-12-31 final production validation перевела host
    на `53d9304`/`ProtectHome=read-only`, см. `docs/isolation/2026-12-31-production-validation.md`
    и `docs/isolation/2026-12-31-gate-g4-smoke.md`.

- Phase 3.3 native draft Stop завершён (2026-12-30, Issue #56): реализован и покрыт loopback
  mock-тестами; schema остаётся v8 (миграции нет), инварианты I1/I2/I5/I6/I7/I10/I11 сохранены.
  - `ghost-link-tg`: добавлен `DraftOptions { can_stop, keep_on_stop }` (false-флаги не входят в
    JSON) и `TelegramClient::send_message_draft_with_options`; существующий
    `send_message_draft(chat_id, draft_id, text)` остаётся совместимым и шлёт прежний JSON.
    Streaming worker использует `can_stop: true`, `keep_on_stop: true` (кнопка Stop и сохранение
    draft при нажатии). Валидация положительных `chat_id`/`draft_id`, лимита 4096 UTF-16,
    строгого `true`, sanitized/token-safe ошибок и single-attempt без retry сохранена.
    `getUpdates` парсит `stopped_message_generation` в typed
    `Update::StoppedMessageGeneration`: только `update_id`, optional `chat_id`/`chat_kind`,
    `draft_id`, optional положительный `message_thread_id`; extra/`from` игнорируются, raw
    payload не хранится/не логируется, malformed/missing поля остаются `None` или non-object →
    `Unsupported`; groups/channels/strangers не исполняются.
  - `ghost-link-core::ingress`: экспортированы `StoppedGenerationUpdate`,
    `AcceptedStoppedGeneration`, `StoppedGenerationAdmission`,
    `StoppedGenerationRejectReason`, `admit_stopped_generation`. Чистая проверка требует строго
    private chat, положительный numeric `chat.id` в allowlist (в private chat это user ID) и
    положительный `draft_id`; missing/invalid chat → MissingChat, не-private → NotPrivateChat,
    stranger/empty allowlist → NotAllowlisted, missing/zero/negative draft → InvalidDraftId;
    `from.id` отсутствует, ревью-причины без ID/контента. `admit_update`/`admit_callback` не
    изменены.
  - `ghost-linkd::poller`: `Update::StoppedMessageGeneration` проходит admission первым; rejected
    молча продвигает offset, инкрементит `rejected`, не пишет inbox, не шлёт Telegram/не зовёт
    backend. Accepted вызывает `Dialogue::handle_stopped_generation(chat_id, draft_id)` до
    acknowledge, инкрементит `PollReport.stopped`; inbox-строки нет (нет from/date/текста).
    `PollReport` получил поле `stopped`; лог батча его выводит; offset после accepted/rejected
    проверен тестами.
  - `ghost-linkd::dialogue`: `handle_stopped_generation(chat_id, draft_id)` валидирует
    положительные ID, находит run по `id == draft_id`, требует active status и
    `run.chat_id == chat_id`; unknown/inactive/wrong-chat игнорируются на debug без действий.
    Per-run in-memory claim (`native_stop_runs`) гарантирует один interrupt
    (`?resume=false`) на run; duplicate/replayed stop — no-op без второго interrupt/notice.
    Перед interrupt drafts останавливаются и подавляются для run (`stop_streaming` +
    `suppressed_draft_runs`), поздние streaming-события не пересоздают draft worker (проверка
    под lock до/после await); `/cancel`, successful interrupt, финализация и reconcile также
    очищают/прунят подавление. Успех: очищает `queued_prompts` сессии (как `/cancel`), не шлёт
    немедленный reply/callback answer, терминальный `RUN_ABORTED_NOTICE`/cleanup приходят из
    interrupted SSE event/reconcile. Ошибка interrupt: лог только run/session/chat ID + static
    `error_kind`/`status` (без описания ошибки/контента), run и очередь не меняются, drafts
    остаются подавлены, одно статичное informational notice `STOP_FAILED_NOTICE` через outbox,
    без авто-повтора; повторный stop не шлёт второе notice. Claim/подавление in-memory,
    очищаются при terminal transition/reconcile; schema v8 без изменений.
  - Тесты: 481 тест + 1 doctest (core 46, opencode 80, store 49, tg 35, ghost-linkd 262 unit +
    9 CLI); новые +14: core +3 (admission allowed/stranger/group/channel/missing/malformed/Debug),
    tg +3 (stopped parsing tolerant/extra/no raw payload, stop flags JSON/omit false,
    validation before network), ghost-linkd +8 (dialogue native stop success/queue/draft
    suppression/duplicate/terminal notice, ignored IDs/wrong chat/inactive, interrupt failure
    notice/no retry/queue preserved, static log fields; poller accepted stop offset/one interrupt/
    queue clear/draft flags/no inbox, rejected batch silent+offset+no content logs, interrupt
    failure notice/duplicate/offset/queue; SSE interrupted final notice). Валидация: fmt,
    clippy -D warnings, workspace tests; повторные прогоны новых stop-тестов стабильны.
    Реальная сеть/секреты/хост не использовались; новых крейтов нет (`deny.toml` не менялся);
    целевой хост остаётся на `33445d4`/schema v6/units disabled.
  - Ограничения Phase 3.3: per-run остановка/подавление in-memory — crash после успешного
    interrupt до offset acknowledge может после рестарта привести к повторному interrupt по
    redelivered stop; уже отправленный в сеть in-flight draft-запрос может дойти один раз;
    stop во время нормального завершения может не отменить финальный ответ; failure notice идёт
    через outbox (может быть отложен/повторён как informational); Gate G4 и live redeploy
    current main (Phase 3.3/4.1–4.4) pending.

- Phase 4.3.1 завершён (2026-12-30, Issue #54): reconcile открытых подтверждений с OpenCode на
  startup и каждом SSE reconnect; schema остаётся v8 (миграции нет), инварианты I1/I2/I4/I5/I7/
  I10/I11/I12 сохранены.
  - `ghost-link-opencode`: добавлены `session_permissions(session_id)` (`GET
    /api/session/{id}/permission`) и `session_forms(session_id)` (`GET /api/session/{id}/form`):
    safe session-ID валидация до построения пути, один HTTP-запрос без retry, Basic auth,
    разбор `{data:[...]}`, отклонение blank ID/несовпадающего sessionID, safe form IDs,
    tolerant к optional `state` и неизвестным полям, ошибки санитизированы/scrubbed (session ID,
    пароль, Basic auth, base URL) и token-safe. Loopback mock/contract/fixture/validation тесты
    покрывают пути/auth/парсинг/unknown fields/malformed/unsafe IDs/API+transport errors/no retry.
  - `ghost-link-store`: добавлен атомарный `invalidate_pending_permission_action_for_session`
    (только unconsumed permission kind, key+session match; busy/form/stale/other-session не
    затрагиваются) без изменения схемы; store-тест проверяет kind/session/one-time изоляцию.
  - `ghost-linkd::dialogue`: `reconcile_server_confirmations` вызывается в `reconcile` до
    локального expiry/resume и финализации run. Relevant-сессии: `active_runs`, unconsumed
    permission actions, active forms (BTreeSet deterministic, safe session IDs, cap 64). Для
    каждой сессии — по одному `session_permissions` и `session_forms` без удержания mutex store
    на await. Если любой из двух вызовов упал (transport/API/malformed) — fail-safe на сессию:
    локальные permissions/forms/UI не трогаются, логируются только session_id + статические
    error kind/HTTP status, авторешений/cancel нет, другие сессии продолжают, локальный expiry/
    resume работает. При успехе обоих чтений: локальные permission actions с request_id вне
    server pending атомарно consume-ятся (expiry task aborted, keyboard чистый best-effort, без
    `reply_permission`); локальные active forms вне server pending (или с non-`pending` state)
    инвалидируются в cancelled с очисткой контента/actions, abort expiry и снятием клавиатур
    без `cancel_form`. Server-pending permissions/forms, неизвестные локально, проходят обычные
    обработчики (active run + positive private owner, полный escaped контент/документ до кнопок,
    TTL actions/expiry, fail-closed deny/cancel, без auto decision); дубли/seen
    (`permission_request_seen`, `get_pending_form`) и active/submitting/terminal не пересоздаются, локальный
    прогресс/keyboards/Always/siblings/form current_field+answers сохраняются, `submitting`
    cleanup идёт без resubmit. Порядок: stale expiry → server confirmations → local form
    reconcile → local permission reconcile → outbox/run finalization. Тесты: 467 тестов + 1
    doctest (core 43, opencode 80, store 49, tg 32, ghost-linkd 254 unit + 9 CLI); новые +26:
    opencode +6, store +1, ghost-linkd +19 (reconcile recovery/dedup/long documents/delivery
    failures/fetch+malformed fail-safe/multi-session/inactive/seen+terminal/submitting/TTL expiry/
    no-content logs + SSE connect/reconnect integration). Валидация: fmt, clippy -D warnings,
    workspace tests (повторные прогоны стабильны), check-repo/check-config; CI 5 checks green.
    Реальная сеть/секреты/хост не использовались; новых крейтов нет (`deny.toml` не менялся);
    целевой хост остаётся на `33445d4`/schema v6/units disabled.
  - Ограничения Phase 4.3.1: reconcile выполняется только на startup/SSE reconnect (не
    постоянный poller); при ошибке чтения локальный UI остаётся до следующего успешного
    reconcile или TTL expiry; recovered permission UI не содержит строку `Working directory:`
    (session list endpoint не отдаёт event location); pending permission/form после неудачного
    reply остаётся на сервере до завершения/interrupt/expiry run, но не пересоздаётся и не
    переотправляется автоматически; узкие crash-окна между server-read и созданием action/
    отправкой клавиатуры; Gate G4/live redeploy pending (native Stop и Phase 4.4 завершены).

- Phase 4.3a завершён (2026-12-30, Issue #52): recovery part 1 (stale-update confirmation и
  >24 ч offline-gap reporting) реализован и покрыт loopback mock-тестами; schema v8 добавляет
  `runtime_state`, не ослабляя I1/I2/I5/I6/I7/I11/I12.
  - `ghost-link-core::ingress`: добавлены `CallbackAction::StaleMessageConfirm` (`sa:<key>`) и
    `CallbackAction::StaleMessageDiscard` (`sd:<key>`) с `is_stale_message()`, строгим парсером/
    лимитом 64 байта/ключом 16–32 lowercase hex, redacted `Debug`; существующие busy/permission/
    form действия и префиксы не изменены. Экспортирована чистая `is_message_stale(message_date,
    now, stale_after_secs)`: stale только при строгом `now - message_date > stale_after_secs`,
    future/clock-skew и граница `==` свежие, арифметика в `i128` (без overflow).
  - `ghost-link-store` schema v8 (`SCHEMA_VERSION = 8`): пошаговая миграция v7→v8 сохраняет все
    строки/таблицы и создаёт `runtime_state(key TEXT PRIMARY KEY, value INTEGER NOT NULL,
    updated_at INTEGER NOT NULL)` для небольших числовых маркеров без контента; валидируемые
    ключи 1–64 lowercase ASCII/цифры/`_`, `get_runtime_state`/`set_runtime_state`. Добавлены
    `PENDING_ACTION_KIND_STALE_MESSAGE = "stale_message"` (использует существующие
    `pending_actions`/`prompt_text`, redacted `Debug`, kind/user/chat/TTL-bind),
    `list_unconsumed_stale_message_actions` и атомарный `claim_expired_stale_message_action`
    (только `stale_message`, `expires_at <= now`, не трогает busy/permission/form).
  - `ghost-linkd::dialogue`: `Dialogue` получил настраиваемый `stale_message_secs` (production
    из `timeouts.stale_message_secs`, default 300) и инъектируемый clock (тесты); stale-проверка
    выполняется до парсинга команд/form/busy/prompt. Stale команды и plain text не исполняются
    молча: создаётся durable `stale_message` pending action (origin text в `prompt_text`,
    TTL `confirmation_ttl_secs`, bind from/chat, session None, key 32 hex) и отправляется
    прямое интерактивное подтверждение (не outbox): HTML-escaped полный исходный текст +
    кнопки **Send anyway** / **Discard**; при >3500 UTF-16 сначала шлётся документ
    `stale-message-<short>.txt`, кнопки — только после успешной загрузки; ошибка документа —
    без кнопок/без action, fail-closed notice; ошибка клавиатуры — consume action + notice,
    inbox row завершается `done` (offset двигается, без redelivery). Stale сообщения без
    текста получают статический `ONLY_TEXT_SUPPORTED_REPLY` без action. Confirm callback
    атомарно consume-ит action, best-effort снимает клавиатуру, отвечает callback и один раз
    запускает сохранённый оригинал через обычный fresh path (тот же strict command parser;
    plain text — обычная логика prompt/busy/queue/текущей свободной формы; до подтверждения в
    форму/busy не попадает); ошибка prompt/OpenCode сохраняет существующую семантику без
    авто-повтора. Discard consume-ит/снимает клавиатуру/кратко отвечает без backend/session
    изменений. Expired/wrong-user/group/malformed/wrong-kind/replayed callbacks отвечают
    unavailable и не исполняют; TTL проверяется лениво (`expires_at <= now` expired),
    `reconcile` атомарно забирает истёкшие stale actions, best-effort снимает клавиатуры и
    шлёт notice; неистёкшие сохраняются и подтверждаемы после рестарта; фонового expiry-таска
    для stale нет. Логи содержат только chat_id/threshold/document/statuses, без текста/
    prompt_text/key.
  - `ghost-linkd::poller`: после каждого успешного `getUpdates` (включая пустой/timeout poll)
    читается/обновляется `runtime_state.last_poll_at` (Unix seconds; max с предыдущим значением,
    future/clock-skew не регрессируется). First start (нет значения) — без отчёта. При строгом
    gap > 86 400 с (24 ч) в durable outbox (`NewOutboxMessage::text`, purpose notification)
    ставится по одному уведомлению на каждый allowlisted numeric ID как positive private chat
    (без групп/посторонних) с per-incident dedupe `offline-gap:<previous>:<chat_id>`; затем
    `last_poll_at` обновляется; повторные poll/restart не дублируют, crash между enqueue и
    обновлением маркера подавляется dedupe; новый отдельный gap-инцидент отчитывается снова.
    Failed `getUpdates` не обновляет `last_poll_at` и не отчитывается (поведение retry/backoff
    не изменено); stale-сообщения после gap всё равно идут через подтверждение. Логи только
    `gap_secs/recipients/inserted`, без user IDs/контента; текст notice без count/контента/IDs.
  - Тесты: 441 тест + 1 doctest (core 43, opencode 74, store 48, tg 32, ghost-linkd 235 unit +
    9 CLI); новые +25: core +2 (stale callbacks parser/admission/redaction, freshness boundary/
    clock skew), store +4 (v7→v8 migration preserving all rows/outbox/forms/stale action, runtime
    state CRUD/validation/persistence, stale action kind/user/chat/TTL/one-time, expiry claim
    isolating kinds), ghost-linkd +19 (stale boundary/fresh/stale command confirm-once/double
    click, escaped plain text/prompt-once, confirmed prompt failure no-retry, discard, long
    document-before-buttons/doc+keyboard fail-closed, wrong-user/TTL boundary/expiry reconcile,
    restart/reconcile keep unexpired, stale form not routed before confirm then current-state
    form answer, confirmed busy-session choice, stale logs redaction; poller stale confirm/discard/
    duplicate update, stranger/group/wrong-user/wrong-kind/expired/replay callbacks, keyboard
    failure fail-closed, first-start/short-gap/failed-poll contact tracking, >24h outbox report
    recipients/dedupe/restart/new incident, crash-window dedupe, clock skew/extreme gap, stale
    after gap interaction, gap log no-ID/no-content). Повторные прогоны новых тестов и всего
    suite стабильны; реальная сеть/секреты не использовались; новых крейтов нет (`deny.toml` не
    менялся).
  - Ограничения Phase 4.3a: gap-отчёт выполняется на первом успешном poll после рестарта/
    reconnect (если первый poll падает, отчёта до успеха нет); stale expiry UI-очистка ленивая
    (по клику или на reconcile), без фонового таймера; узкие crash-окна вокруг создания
    stale action→отправки клавиатуры (action может истечь без показанного prompt) и consume→
    dispatch (одноразово, без дублей); stale сообщения без текста получают статический ответ
    без action; `last_poll_at` хранит только числовой timestamp (без контента); target host
    остаётся на `33445d4`/schema v6, Phase 4.1/4.2/4.3a не выкатывались; Phase 4.3.1 и Phase 4.4
    завершены выше; native Stop завершён; Gate G4/live redeploy pending.

- Phase 4.2 завершён (2026-12-30, Issue #50): durable Telegram delivery outbox реализован и
  покрыт loopback mock-тестами; финальные ответы, ответы и уведомления доставляются через SQLite
  outbox, интерактивные действия/подтверждения не стали ретраиться.
  - `ghost-link-tg`: `TelegramError::Api { retry_after }` и helper `TelegramError::retry_after()`;
    `MAX_RETRY_AFTER_SECS = 86_400`; `parameters.retry_after` парсится только для HTTP/error_code
    429, только положительный JSON integer с clamp до 86400; отсутствие/malformed/0/отрицательные/
    дробные/строковые/не-429 значения → `None`; низкоуровневые методы остаются single-attempt,
    token-safe/санитизированными, без авто-повтора. Loopback-тесты 429/retry_after/redaction/
    malformed/absurd/HTTP 400 с parameters.
  - `ghost-link-store` schema v7 (`SCHEMA_VERSION = 7`): пошаговая миграция v6→v7 сохраняет все
    строки/таблицы; таблица `outbox`: `id`, положительный `chat_id`, `kind` (`text`/`html`/
    `document`), BLOB `payload`/`fallback_payload`, `parse_mode`, `filename`, `caption`, `purpose`
    (`notification`/`final_answer`/`run_notice`), `run_id`, unique `dedupe_key`, `status`
    (`pending`/`sending`/`done`/`failed`/`superseded`), `attempts`, `next_attempt_at`/timestamps в
    Unix ms, `sent_message_id`, статический `last_error_kind`; CHECK требует payload только для
    pending/sending и запрещает payload/fallback в terminal; `PRAGMA secure_delete=ON`; ручной
    redacted `Debug` (payload/fallback/filename/caption скрыты). Реализованы атомарные enqueue/
    batch+dedupe, strict global FIFO claim (один `sending`, по возрастанию id), reschedule retry,
    done/failed/scrub, восстановление `sending`→`pending` due now, HTML→plain конвертация текущего
    и последующих pending chunks того же final-answer run, атомарное `superseded` документа +
    вставка chunks, агрегаты `outbox_run_state`/`active_outbox_count_for_run`, counts, list/get,
    валидация (размеры/UTF-8/HTML fallback/filename/dedupe/purpose/static error kind); ошибки без
    содержимого. Terminal content очищается, сохраняется минимальная metadata/dedupe.
  - `ghost-linkd`: один фоновый outbox worker стартует в `main` при запуске демона; просыпается
    по enqueue notify и next due time, не держит mutex store во время сетевых await, при старте
    восстанавливает interrupted `sending` в `pending` due now. Outboxed: текстовые ответы/заметки
    (чанки 4096), финальные ответы (Markdown→HTML чанки ≤4000 UTF-16 с plain fallback; >12000 —
    `ghostlink-response.md` с fallback на chunks). HTTP 429 ставит ровно `retry_after` (не раньше;
    missing/zero/malformed → backoff); network loss/timeout/5xx — bounded exponential backoff с
    jitter (base 1 с, cap 5 мин, `[base/2, base]`), повторы продолжаются через ≥10-минутный
    простой; прочие non-retryable 4xx → `failed` со статическим логом. HTML 400 parse/entity/tag
    rejection сразу конвертирует текущий и последующие чанки в plain; transient document failure
    ретраится, permanent — атомарно superseded chunked fallback. Final-answer rows имеют
    детерминированные dedupe-ключи `final:<run_id>:document`/`final:<run_id>:chunk:<i>`; run
    становится `Done` только после доставки всех rows; reconcile пропускает уже поставленные в
    очередь final answers и довершает run, если rows уже доставлены до краша; следующий queued
    prompt стартует после terminal доставки/cleanup (final answer или run notice); permanent
    ошибка финального ответа → run `Failed` + одно notice, prompt не переигрывается. Прямыми/
    эфемерными без outbox-ретраев остались busy/permission/form keyboard+document, cleanup
    `editMessageReplyMarkup`, `answerCallbackQuery`, `sendMessageDraft`; fail-closed/one-time TTL
    семантика сохранена (информационные notice после fail-closed могут идти через outbox).
    Логи outbox содержат только id/chat/kind/purpose/attempts/error_kind/коды, без content/token/
    Telegram description; `/status` счётчик outbox не добавлялся.
  - Тесты: 416 тестов + 1 doctest (core 41, opencode 74, store 44, tg 32, ghost-linkd 216 unit +
    9 CLI); новые +23: tg +1 (429 retry_after normalization/malformed/absurd/redaction), store +6
    (v6→v7 migration, FIFO/dedupe/multi-chat, retry/scrub/recovery, HTML fallback, document
    supersede, validation/redacted Debug), ghost-linkd +16 (manual outbox text delivery, network
    drop retry, 429 not-before/fallback, 10-minute 5xx retries cap 5 мин, final-answer gating/
    queue/reconcile/dedupe, crash-finalization, multi-chunk gating, HTML plain fallback, document
    success/transient retry/permanent fallback, non-retryable notification, restart recovery,
    interactive exclusion, no-content log capture; плюс backoff unit tests). Реальная сеть/секреты
    не использовались; новых внешних крейтов нет (`tokio` feature `sync` включён для Notify;
    `deny.toml` не менялся).
  - Ограничения Phase 4.2: строгий глобальный FIFO по id означает head-of-line blocking (один
    retry_after/медленный чат задерживает последующие элементы; для одного владельца приемлемо);
    fallback-chunks документа вставляются новыми id в конец очереди; при неопределённом таймауте/
    краше после принятия Telegram информационное сообщение может продублироваться (действия —
    никогда); узкие crash-окна остаются между terminal transition/cleanup и стартом следующего
    queued prompt; pending/sending payload хранится в SQLite (0600) и очищается в terminal
    (логически + `secure_delete`); native Stop (Phase 3.3), Phase 4.3 recovery и Phase 4.4
    laptop ops завершены выше; live redeploy Phase 4.1–4.4 не выполнялся — целевой хост остаётся
    на `33445d4`/schema v6, временный стек остановлен, units disabled.

- Phase 4.1 завершён (2026-12-30, Issue #48): throttled Telegram streaming drafts реализованы и
  покрыты loopback mock-тестами; финальная доставка осталась прежней.
  - `ghost-link-tg`: добавлен `TelegramClient::send_message_draft(chat_id, draft_id, text)` для
    `POST sendMessageDraft` с JSON `chat_id`/`draft_id`/`text`; до сети валидируются положительные
    `chat_id` (приватный чат) и `draft_id`, длина текста ≤4096 UTF-16 code units (пустой текст
    допустим); результат строго `true`, ошибки token-safe/санитизированы и не содержат текст,
    один запрос без retry; `MAX_DRAFT_TEXT_UTF16_UNITS` экспортирован. `can_stop`/`keep_on_stop`
    не отправляются (native Stop остаётся Phase 3.3).
  - `ghost-link-opencode`: минимальные устойчивые декодеры `session.text.started`/`delta`/`ended`
    (`SessionTextStarted`/`SessionTextDelta`/`SessionTextEnded`) и `session.tool.*`
    (`SessionToolEvent`, `ToolEventStatus`: input.started/ended, called, progress, success,
    failed); декодируются только session/message/ordinal/id/name/status и текст/дельта, сырые
    input/arguments/command/error/progress не сохраняются; `Debug` редактирует текст/имена;
    ошибки статичные без payload; неизвестные/некорректные события отклоняются.
  - `ghost-linkd` (`streaming.rs` + `Dialogue`): streaming-события обрабатываются только для
    сессии с активным run; черновик привязан к положительному приватному чату владельца и
    использует `draft_id = run.id` (положительный уникальный на run). Контроллер накапливает
    assistant-текст по частям (`ended` авторитетен, поздние delta после `ended` игнорируются),
    показывает короткую строку `Tool: <name> — running/completed/failed` (имя — только безопасный
    ASCII-идентификатор ≤32 символов `[A-Za-z0-9_.-]`, иначе generic `Tool — <status>`; без raw
    JSON/аргументов/команд/ошибок), схлопывает control-символы и обрезает превью по границе
    Unicode scalar до ≤4096 UTF-16 с `…`. Отправка — один фоновый worker на run, только при
    изменении видимого превью, с coalescing последнего состояния и throttle ≥1 с (production
    default 1 с, в тестах конфигурируемо); очереди отправок нет. Ошибки `sendMessageDraft`
    non-fatal (debug-лог только static error kind/code), не влияют на SSE/poller/финальный ответ.
    Malformed/unknown/other-session/duplicate/stale события игнорируются на debug-уровне без
    содержимого. Pending draft abort+await перед финальным обычным ответом/уведомлением,
    `/cancel`, успешным Interrupt-and-send, queued следующим run и stale cleanup в reconcile;
    `reconcile` также сбрасывает стримы неактивных run. Финальный ответ по-прежнему идёт через
    `send_assistant_answer` (`sendMessage` HTML/plain chunks или `sendDocument`); permission/form
    UI не изменены. SQLite остаётся schema v6; черновики не персистятся и не логируются,
    `send_assistant_answer` семантика не изменена.
  - Тесты: 393 теста + 1 doctest (core 41, opencode 74, store 38, tg 31, ghost-linkd 200 unit +
    9 CLI); новые +19: tg +3 (payload/empty text/валидация UTF-16 до сети/false/API/non-JSON
    ошибки без утечки текста и без retry), opencode +2 (contract fixture text/tool декодеры,
    redacted Debug, malformed ошибки без payload), ghost-linkd +14 (5 pure-контроллер:
    throttle/changed-only/coalescing, tool line/sanitizer, truncation/UTF-16/control, ended/
    multi-part/dedup; 9 интеграционных: text+tool drafts→normal final, non-fatal draft failure,
    malformed/duplicate/other-session/non-private ignore, pending abort before final, cancel/next
    run distinct draft_id, queued next run distinct draft_id, reconcile abort, per-chat/session
    isolation, no-content log capture). Реальная сеть/секреты не использовались; новых внешних
    зависимостей нет; `deny.toml` не менялся.
  - Ограничения Phase 4.1: drafts эфемерные (private-only, ~30 с) и показывают только начало
    превью до 4096 UTF-16; native Stop (Phase 3.3) pending; Phase 4.2 outbox/`retry_after`/
    network retry следующий; при abort уже отправленный в сеть in-flight draft-запрос может
    дойти до Telegram (узкое окно, эфемерно, финальное обычное сообщение авторитетно); после
    ошибки одинаковый preview не ретраится до нового изменения текста/статуса; live redeploy
    Phase 4.1 не выполнялся — целевой хост остаётся на предыдущем `33445d4`/schema v6, временный
    стек остановлен, units disabled; interactive live smoke (включая streaming) остаётся.

- Phase 3.4 live redeploy выполнен (2026-12-29, Issue #46): на целевом хосте обновлены binary,
  units и SQLite state, startup smoke с mock provider прошёл; временный стек остановлен.
  - Артефакты: main `33445d4` (Phase 3.4b); release `ghost-linkd` SHA256
    `f7990f16663586330916580b26bbe2190ee485a39dcfe6e8a938768edfd779e3`; установлен
    `/usr/local/bin/ghost-linkd` (`root:root` `0755`); прежние binary/config/DB/units сохранены
    в root-only backup; установлены текущие `deploy/systemd/{ghost-linkd,opencode}.service`
    (`root:root` `0644`; `opencode.service` с `Environment=XDG_CONFIG_HOME=/etc`);
    `systemd-analyze verify` и `ghost-linkd --check-config` (как `ghostlink`) прошли.
  - Миграция SQLite: до обновления v3 (`inbox=16` все done, `chat_state=1` с session, `runs=6`
    — 5 done и 1 aborted, `pending_actions=1` consumed `busy_choice`, `queued_prompts=0`,
    active_runs=0, `quick_check=ok`); после старта v6 — все старые строки сохранены, появились
    таблица `pending_forms` и колонки/индексы v4/v5/v6 (`chat_state.project_name`, message_id/
    permission/form поля `pending_actions`), `pending_forms=0`, `queued_prompts=0`,
    active_runs=0, `quick_check=ok`.
  - Startup smoke: `opencode.service` active, OpenCode 2.7.0 ready (`/api/info` без auth 401,
    с Basic auth 200 JSON 2.7.0); `ghost-linkd.service` active под `ghostlink` (OpenCode под
    `agent`), стабильный MainPID ≥10s, `NRestarts=0`, `Result=success`; sanitized startup
    journal содержит ожидаемые маркеры и 0 WARN/ERROR, без токена/пароля/Basic auth; Telegram
    command menu (`getMyCommands`) включает `start, help, projects, project, new, sessions,
    resume, models, model, status, cancel`; слушатели 4096/14099 только loopback; несвязанный
    реальный OpenCode на `127.0.0.1:49374` не затронут; state/config/credential permissions не
    изменились.
  - Model catalog nuance: на холодном OpenCode `/api/model?types=chat` (и location-scoped) сразу
    после старта до создания сессии возвращал 0 моделей; после создания сессии и provider
    warm-up (~0.5–1.2s) вернул 10 enabled chat models, включая `mockmock/mock-model` и free
    models OpenCode; временная smoke-сессия удалена. Известное поведение/ограничение: `/models`
    на свежем холодном OpenCode без активности сессий может быть пустым до первого
    session/provider warm-up.
  - После smoke временный mock-стек OpenCode/`ghost-linkd` остановлен; units остаются
    `disabled` at boot, постоянный live daemon не оставлен. Interactive owner-driven live
    Telegram smoke (permissions/forms/context/models) требует согласованного окна Telegram или
    отдельного test token; полная production readiness и интерактивная проверка всех flow не
    заявлены. Доказательства: `docs/isolation/2026-12-29-live-redeploy-3.4.md`.
- Phase 3.4b завершён (2026-12-29): `/models`, `/model <provider/model>` и строка `Model:` в
  `/status` реализованы и покрыты loopback mock-тестами; Phase 3.4 (work context) завершён.
  - `ghost-link-core::ingress`: `Command` расширен `Models` и `Model(String)`; `/models` —
    строго no-argument, `/model <provider/model>` — ровно один аргумент (формат `provider/model`,
    split по первому `/`, чтобы modelID мог содержать `/`). Валидация: аргумент ≤256 символов,
    providerID 1–128 ASCII alnum/`.`/`_`/`-` без ведущей `.` и `..`, modelID 1–256 ASCII
    alnum/`.`/`_`/`-`/`/`/`:`/`@` без ведущей `.`/`/`, конечной `/`, `..`, `//`; variant 1–64
    ASCII alnum/`.`/`_`/`-`; пробелы/control/URL/query/`\`/traversal отклоняются. Ошибки не содержат
    raw args (`MissingArgument`/`UnexpectedArguments` → usage, `InvalidArgument` → invalid),
    `Debug` `Command` редактирует аргумент; экспортированы `is_valid_model_arg`,
    `is_valid_model_id`, `is_valid_model_provider_id`, `is_valid_model_variant`, `split_model_arg`
    и константы длин; `/help` и Telegram `setMyCommands` дополнены `/models` ("List available
    models") и `/model` ("Set model for current session").
  - `ghost-link-opencode`: добавлены `ModelRef` (`id`, `providerID`, optional `variant`),
    `Session.model: Option<ModelRef>` (старые fixture без model парсятся), минимальный устойчивый
    `ModelInfo` (`id`, `modelID`, `providerID`, optional `name`/`enabled`/`status`, неизвестные
    metadata игнорируются) и `list_models(&Path)`/`set_session_model(&str, &ModelRef)`.
    `list_models` валидирует trusted-style directory (non-root absolute UTF-8 без `..`), вызывает
    `GET /api/model?location[directory]=<directory>&types=chat` с URL-query кодированием, проверяет
    непустые безопасные ограниченные id/modelID/providerID, редактирует directory в API errors и
    делает один запрос без retry. `set_session_model` валидирует safe session-id и
    model/provider/variant до сети, отправляет `POST /api/session/{sessionID}/model` с
    `{"model":{"id":...,"providerID":...}}` (optional `variant`), ожидает `204 No Content`,
    редактирует значения модели вместе с credentials/base URL в API errors и делает один запрос
    без retry; `get_session` возвращает `.model` для `/status`.
  - `ghost-linkd`: `/models` берёт текущий доверенный проект (нет проекта — безопасный ответ
    `NO_PROJECTS_REPLY`), read-only и разрешён при активном run, вызывает `list_models` для
    доверенного пути, оставляет только enabled (`enabled != false`), дедуплицирует и сортирует по
    providerID/modelID (детерминированный tie-break по catalog id), санитизирует/схлопывает
    control/whitespace в name и обрезает до 80 символов, выводит `- provider/model — name` с
    маркером `(current)` (через `get_session`, только если сессия принадлежит проекту; ошибка
    lookup не ломает список), ограничивает вывод 30 строками с footer count/hint, пустой каталог —
    краткий none-ответ, ошибка — статичный безопасный ответ; логи содержат только chat_id,
    count/status, без имён/ID моделей и путей. `/model <provider/model>` валидирует синтаксис,
    требует доверенный проект и сохранённую сессию (без неявного создания), блокируется при
    активном run текущей сессии (`/cancel` hint), вызывает `get_session`, требует точное
    совпадение `location.directory` с текущим доверенным путём (missing/mismatch → отказ
    fail-closed), получает каталог `list_models` и требует точное совпадение enabled
    `providerID`+`modelID`, затем один раз вызывает `set_session_model` с
    `ModelRef{id:modelID, provider_id, variant:None}` и подтверждает `provider/model`; 404/ошибки
    get/list/set/wrong project/unknown/disabled → статичные безопасные ответы без эха аргумента,
    без авто-повтора и без локальной записи модели. `/status` добавляет строку `Model:`: при
    online и наличии сессии вызывает `get_session` и показывает `providerID/modelID[#variant]`
    (валидные поля), `none` при отсутствии модели/сессии, `unavailable` при ошибке lookup,
    невалидных данных или offline (offline не делает лишний session lookup); остальные строки и
    pending counts сохранены, store/OpenCode ошибки не роняют статус. Новых callbacks/pending
    actions нет; permissions/forms/busy/queue/cancel/reconcile не изменены; SQLite schema остаётся
    v6 (миграции v7 нет; выбранная модель живёт в состоянии сессии OpenCode).
  - Безопасность/инварианты: I1/I2 без изменений (admission до парсинга/действий, unauthorized/
    group silent, backend не вызывается); I8 расширен — каталог и выбор модели привязаны к
    текущему доверенному `[projects]` directory, `/model` принимает только валидный
    `provider/model` и точное enabled-совпадение из каталога проекта после проверки точного
    location текущей сессии, raw paths/URLs/disabled/unknown/other-project модели отклоняются;
    I5/I6 сохранены (`/model` блокируется при активном run, один POST без retry, prompt не
    повторяется); I10/I11 — клиент редактирует directory/model values/credentials/base URL в
    ошибках, логи содержат только chat_id/count/status, имена/ID моделей показываются только
    владельцу в Telegram и не пишутся в SQLite/логи.
  - Тесты: 374 теста + 1 doctest (core 41, opencode 72, store 38, tg 28, ghost-linkd 186 unit +
    9 CLI); новые +15: core +1 (model arg validation/split/Command), opencode +9 (contract +2:
    ModelRef/Session.model старые и новые fixture, ModelInfo full/minimal/unknown fields; mock +6:
    get_session model, list_models query encoding/parse, malformed/error scrub/no-retry,
    set_session_model JSON/204/variant, bad status/error scrub/no-retry, transport single attempt;
    validation +1: model refs/directories до сети), ghost-linkd +5 (`/models` sorted/enabled/
    sanitized/dedupe/current marker/active run/project scope; `/models` empty/disabled/error/cap;
    `/model` exact success/slash modelID/unknown/disabled/no POST/status/models after selection;
    `/model` no session/active-run/location mismatch/404/500/list/set errors/static replies;
    `/status` model variant/none/invalid/lookup failure/offline and existing lines). Реальная
    сеть/секреты не использовались; новых внешних зависимостей нет; `deny.toml` не менялся.
  - Ограничения Phase 3.4b: выбор variant через Telegram не предусмотрен (в POST всегда
    `variant: None`; `/status` показывает variant, если OpenCode его вернул); модель не хранится
    локально — источник истины OpenCode session state; `/models` показывает первые 30 после
    сортировки (footer сообщает остаток); lookup/list/set — один HTTP-вызов без авто-повтора;
    переключение модели только для текущей сессии и только при отсутствии активного run;
    callbacks/кнопок для моделей нет; при ошибке `get_session` в `/status` строка `Model:`
    становится `unavailable`; native Stop (Phase 3.3) pending; известное поведение `/models` на
    холодном OpenCode без активности сессий — пустой каталог до первого session/provider
    warm-up; live redeploy Phase 3.4 выполнен 2026-12-29 (main `33445d4`, schema v6, startup
    smoke с mock provider; временный стек остановлен, units disabled); interactive live smoke
    permissions/forms/context/models и production decisions (реальный провайдер,
    credentials/rotation, enablement) остаются; Issue #33 (image attachments) в backlog.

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
    stale проекте с активным run session сохраняется до завершения run; live redeploy Phase 3.4
    выполнен 2026-12-29 (main `33445d4`, schema v6, startup smoke с mock provider; временный
    стек остановлен, units disabled).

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
    native Stop (Phase 3.3) остаётся pending; live redeploy Phase 3.4 выполнен позднее
    (2026-12-29, main `33445d4`, schema v6, startup smoke с mock provider; временный стек
    остановлен, units disabled), interactive live smoke и production decisions остаются.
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

- 2027-01-02 — P1.7 host execution завершён (release из main `d1f1e43`, schema v10, cutover,
  fallback safeguards и reboot smoke); sanitized отчёт
  `docs/isolation/2027-01-02-p17-cutover-reboot.md` и синхронизация статус-документов в docs-only
  PR по Issue #134 (закрывает Issue #134 и operational Issue #132/#133); P1.8 security gate
  остаётся следующим этапом.

- 2026-12-31 — Issue #91 (`docs/91-adr-media-attachments`, docs-only): добавлен принятый
  ADR-0006 `docs/adr/0006-media-attachments-albums-pdf-voice.md` (Status Accepted, Date
  2026-12-31) для albums/PDF/voice на основании spike #88; зафиксированы точные лимиты,
  local `pdftotext`, opt-in экспериментальная voice transcription, schema v9 `attachment_json`
  v2 list с обратной совместимостью, I13/I14, out-of-scope и отдельные implementation PR;
  обновлены `docs/adr/README.md` (следующий номер 0007) и STATE/NEXT/CHANGELOG. Код/config/
  units/scripts/host state не менялись; PR впоследствии смержен.

- 2026-12-31 — Issue #88 (`docs/88-media-spike`, PR #90 смержен в main `a0bdad6`):
  опубликован отчёт `docs/spikes/2026-12-31-opencode-media-attachments/README.md` и 15
  санитизированных фикстур; подтверждены ordered `files` до 50 файлов (decoded limit
  20 971 520 байт), отсутствие PDF extraction/magic validation, недоставка prompt audio в
  chat-completions и необходимость явно настроенной модели для experimental transcription.
  Использовано для ADR-0006; код/config/host не менялись.

- 2026-12-31 — Issue #87 (`feat/87-hybrid-health-check`, PR #89 смержен в main `e8be5f4`):
  добавлен read-only `scripts/health-check.py` (stdlib Python 3) с проверками hybrid
  systemd/bridge/single-poller, unauthenticated loopback `/api/info` (HTTP 401 JSON object) и
  опциональными `--db` проверками SQLite через `mode=ro` (schema, `quick_check`,
  `clean_shutdown`, агрегатные counts, FAIL при base64/data URL в attachment metadata);
  `--json` и exit codes 0/1/2, только статический/агрегатный вывод без секретов/ID/строк/путей/
  тел ответов/исключений. Добавлены 35 stdlib-тестов `tests/test_health_check.py`, отчёт
  `docs/isolation/2026-12-31-hybrid-health-check.md` (owner read-only host run: 5/5 PASS,
  exit 0; privileged read-only DB check из local admin контекста: schema 9, `quick_check` ok,
  `clean_shutdown` consistent, active runs 0, outbox pending/sending 0, metadata rows 1 /
  base64-data URL patterns 0, exit 0; SQLite только `mode=ro`, без записи и изменений host
  state; DB failure/leak сценарии покрыты unit-тестами), обновлены runbook/README/docs/
  configuration/architecture/isolation/docs index и `scripts/check-repo.sh`. Host state, units,
  credentials, БД и Rust-код не менялись.

- 2026-12-31 — Issue #85 (`docs/85-image-live`, docs-only PR) фиксирует выполненный в тот же
  день деплой и live-проверку Issue #33: release `ghost-linkd` из main `4b5f4a1` (PR #84
  merged) установлен в `/usr/local/bin/ghost-linkd` (SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; root-only backups
  `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` и
  `/var/backups/ghostlink-4/ghost-link.db.pre-v9`), `--check-config` как `ghostlink` прошёл,
  unit сохранил `ProtectHome=read-only`; SQLite мигрирована v8→v9 с сохранением строк (pre
  counts: inbox 62, chat_state 1, runs 22, pending_actions 10, pending_forms 3, queued_prompts 0,
  outbox 50, runtime_state 3; active runs 0; `quick_check` ok до/после; post-start schema v9 с
  `attachment_json` колонками, active runs 0, `quick_check` ok); startup logs чистые. Локальный
  TUI bridge владельца (вне репозитория) обновлён и live-verified в обе стороны: Telegram→TUI
  фото/image documents JPEG/PNG/WebP ≤10 MiB (caption/fallback, magic/limits, `files` data URL,
  live image дошёл до TUI/OpenCode и модель его увидела, `image forwarded`/`tui_skipped_origin`
  без echo; 16 loopback tests); TUI→Telegram `sendPhoto` multipart с HTML-escaped caption +
  italic signature (до 4 изображений по 10 MiB, canonical names, live image доставлен без echo;
  15 reverse loopback tests; всего 31; backups `.bak-2026-12-31-images` и
  `.bak-2026-12-31-reverse-images`); bridge service active, NRestarts 0, perms сохранены, логи
  без content/secrets. GhostLink bot live verification с реальным OpenCode Go provider: local
  bridge остановлен на окно эксклюзивного polling; synthetic caption
  `Опиши изображение одним предложением`; sanitized логи `image attachment downloaded and
  validated mime="image/jpeg" bytes=5418`, `image prompt accepted by OpenCode run_id=23`;
  реальная модель ответила через durable outbox (`outbox_id=51 kind="html"
  purpose="final_answer" attempts=1`); реальный `shell` permission request прошёл Once/Always/
  Deny и одобрен Once (`decision="once" context="permission once callback"`); journal leak scan
  0 base64/data URL; SQLite metadata only (inbox metadata 1, pending/queued 0, base64/data URL
  counts `[0,0,0]`). Cleanup: graceful stop `clean_shutdown=1`, active runs 0, outbox 51 rows all
  done, schema v9; финальные состояния `opencode.service` enabled+active (4096 health 401),
  `ghost-linkd.service` disabled+inactive (hybrid manual), локальный bridge active; host
  config/hardening сверх предыдущего unit/state не менялись, `/etc` не менялся. Ограничения: одно
  изображение на сообщение (albums/media groups не группируются), ≤10 MiB, JPEG/PNG/WebP only;
  без voice/PDF/других документов; outbound bot reports text/emoji (без bot images); bridge
  TUI→Telegram до 4 изображений, daemon — один attachment; live-проверка синтетическая,
  full production readiness не заявлена. Обновлены docs/STATE/NEXT/CHANGELOG; отчёт
  `docs/isolation/2026-12-31-image-attachments-live.md`; код, unit templates, scripts,
  credentials, локальный bridge и host state этим docs-шагом не менялись.
- 2026-12-31 — Issue #82 (`docs/82-success-exit-verified`, docs-only PR): зафиксировано
  применение `SuccessExitStatus=143` в установленном `/etc/systemd/system/opencode.service` на
  целевом хосте (root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`); `systemd-analyze verify`
  прошёл; `systemctl stop opencode.service` — `ActiveState=inactive`/`Result=success`/
  `ExecMainStatus=143` без `failed`/`reset-failed`; `systemctl start opencode.service` —
  `active`/`Result=success`/`enabled`; unauthenticated `http://127.0.0.1:4096/api/info` — HTTP
  401. Итоговые состояния на тот момент: `opencode.service` active+enabled,
  `ghost-linkd.service` inactive+disabled (hybrid manual), локальный Telegram TUI bridge active;
  deployed binary остаётся main `53d9304` (SHA256
  `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`), schema v8 (позже в тот же
  день обновлён до `4b5f4a1`/schema v9, см. выше); Issue #80 follow-ups закрыты полностью.
  Обновлены только docs/STATE/NEXT/CHANGELOG; код, unit templates, скрипты, credentials и host
  state не менялись.
- 2026-12-31 — Issue #80 (`fix/80-followups`, docs/unit-template-only PR): в шаблон
  `deploy/systemd/opencode.service` добавлен `SuccessExitStatus=143` (OpenCode 2.7.0 выходит с
  143 на SIGTERM; запрошенный `systemctl stop opencode.service` должен завершаться
  `inactive`/`Result=success` вместо failed до `reset-failed`; hardening/остальные строки без
  изменений); на момент PR установленный unit на целевом хосте ещё не был обновлён/проверен
  (host apply/verify затем выполнен 2026-12-31 в Issue #82; см. выше). Политика
  `systemd-inhibit` принята: оставить honest denial (`exit_code=Some(1)`, без sleep lock, runs не
  затронуты, hardening не ослаблен), без широкого polkit-исключения; будущее опциональное узкое
  polkit-изменение требует security review + live verification. NEXT приоритизирован на Issue #33
  (входящие image attachments в daemon + локальный TUI bridge владельца вне репозитория), затем
  закрытие host apply/verify (выполнено в Issue #82) и backlog без scope creep. Обновлены
  README/docs/README/roadmap/isolation/configuration/security/runbook, production-отчёты,
  STATE/NEXT/CHANGELOG; Rust-код/тесты/скрипты/credentials/локальный bridge не менялись.
- 2026-12-31 — final production validation и `ProtectHome=read-only` fix на целевом хосте
  (Issue #78, PR #79, main `ac8570f`): установлен release `ghost-linkd` из main
  `53d9304` (SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; backup
  `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`); `ProtectHome=true` скрывал trusted projects
  под `/home`, `BindReadOnlyPaths` не помог, unit переключён на `ProtectHome=read-only` без bind
  строк (backup `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`, остальные
  hardening-строки без изменений), repo template синхронизирован; `systemd-analyze verify`,
  `--check-config` как `ghostlink` и старт с 8 проектами прошли. С handoff локального bridge
  прошли реальный OpenCode Go `/variant`, `/models` (42 модели), prompt `GHOSTLINK_REAL_OK` и
  permission Once flow для `printf 'ghostlink-real-permission-ok\n'` с outbox delivery; cleanup
  `clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted, outbox 50 all done, `quick_check=ok`,
  schema v8; `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive, bridge
  active. Отчёт: `docs/isolation/2026-12-31-production-validation.md`. Follow-up статус: Issue #80
  обновил `SuccessExitStatus=143` в шаблоне, а Issue #82 применил и проверил его на целевом
  хосте 2026-12-31 (backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; см.
  выше); принял honest-denial политику `systemd-inhibit`, приоритизировал Issue #33 (image
  attachments); hybrid manual `ghost-linkd` сохранён; full production readiness не заявлена
  сверх проверенного.
- 2026-12-31 — production configuration на целевом хосте (Issue #74, PR #75): OpenCode Go provider
  `opencode-go/deepseek-v4.1-flash`, mock удалён, 10-rule baseline без изменений, root-only
  backups; OAuth-credential импортирован в agent-owned
  `/var/lib/opencode/data/opencode/opencode.db` (`0600` в `0700`) через
  `opencode auth import --standalone`, temp export удалён, реальный probe `finish=stop` +
  synthetic `GHOSTLINK_PROBE_OK`, временная сессия удалена, 42 модели; текущий бот-токен оставлен
  без ротации. Hybrid: `opencode.service` enabled/active на loopback `4096` (OpenCode 2.7.0),
  `ghost-linkd.service` disabled/inactive для ручного старта с handoff, локальный Telegram TUI
  bridge active и владеет ботом по умолчанию; на том шаге hardening не менялся. Trusted projects: 8 проектов
  (7 из корня проектов владельца + существующий test project) с traversal/recursive/default ACLs,
  `ghostlink:x` и scoped `safe.directory`; `--check-config` как `ghostlink` прошёл; известен
  cold-start `/api/model` до warm-up. После этого 2026-12-31 final validation задеплоила `53d9304`
  и исправила unit на `ProtectHome=read-only` (см. выше); отчёт
  `docs/isolation/2026-12-31-production-configuration.md`. Позже Issue #80 обновил шаблон
  `SuccessExitStatus=143`, а Issue #82 применил и проверил его на целевом хосте 2026-12-31
  (backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; см. выше); принял
  honest-denial политику `systemd-inhibit` и приоритизировал Issue #33; hybrid manual
  `ghost-linkd` сохранён; production readiness не заявлена сверх проверенного.
- 2026-12-31 — Gate G4 live smoke на целевом хосте (Issue #68, PR #69): interactive owner-driven live
  Telegram smoke (context/models с cold-start warm-up, streaming draft + outbox final, `/cancel`,
  native draft Stop, permission Once/Deny, form option/Cancel, stale Discard, >24h gap notice),
  laptop sleep/wake recovery и live `systemd-inhibit` probe (honest denial `exit_code=Some(1)`,
  hardening сохранён); cleanup: `clean_shutdown=1`, outbox 32 all done, `quick_check` ok, config
  восстановлен, временный стек и mock LLM остановлены, units disabled, локальный TUI bridge
  восстановлен; отчёт `docs/isolation/2026-12-31-gate-g4-smoke.md`.
- 2026-12-30 — Emoji category headers for Telegram reports (Issue #66): `scripts/telegram-report.py`
  отправляет только текстовые HTML `sendMessage`-чанки и генерирует emoji-маркер категории
  (`trace` 🔍, `status` 📊, `report` 📄 / `report.milestone` 🏁, `question` ❓, `warning` ⚠️,
  `error` ❌, `security` 🔒) перед `<code>[CATEGORY · type.subtype]</code> · Pn`; сохранены
  `--type`/`--priority`, HTML-safe chunking до 4000 UTF-16 code units, `--plain`, silent defaults
  для `trace`/`status` с `--silent`/`--loud` и secret-free `--dry-run`. Удалены путь загрузки
  изображений, form-data сборщик, флаг отказа и неиспользуемые файлы изображений; обновлены
  skill, agent docs и stdlib-тесты.
- 2026-12-30 — Live Phase 4 redeploy и технический Gate G4 smoke на целевом хосте (Issue #60,
  PR #61): main `03df7c2`, binary SHA256
  `784cb5dda571e22228457f7c579bff5ee67d3e6b0037ffe8c64763608e987d88`, units `Type=notify`/
  `WatchdogSec=60`, SQLite v6→v8, `kill -9`/watchdog restart с outbox crash notice, OpenCode
  restart reconnect, graceful stop `clean_shutdown=1`; временный стек остановлен, units disabled;
  отчёт `docs/isolation/2026-12-30-live-redeploy-4.md`. Live-часть Gate G4 завершена 2026-12-31
  (см. выше); production decisions остаются.
- 2026-12-30 — Phase 4.3a: stale-update confirmation (`sa`/`sd`, durable one-time TTL
  `stale_message` action, escaped full content/document before buttons, fail-closed delivery,
  confirmed dispatch once through fresh path, lazy TTL + reconcile expiry) и >24h offline gap
  reporting (`runtime_state.last_poll_at`, strict 24h threshold, deduplicated outbox notice to
  allowlisted private chats), schema v8, тесты 441 + 1 doctest (Issue #52).
- 2026-12-30 — Phase 4.2: durable Telegram delivery outbox (schema v7), `retry_after` на 429,
  bounded exponential backoff+jitter для network loss/timeouts/5xx, startup recovery
  interrupted `sending`, HTML→plain и document→chunks fallback, детерминированный dedupe
  финальных ответов с `Done` только после доставки, прямой/эфемерный интерактивный путь без
  outbox-ретраев, очистка terminal payload и redacted Debug/логи; тесты 416 + 1 doctest
  (Issue #50).
- 2026-12-30 — Phase 4.1: throttled ephemeral Telegram streaming drafts (`sendMessageDraft`),
  безопасные streaming-декодеры OpenCode text/tool событий, короткая строка статуса инструмента,
  throttle/coalescing/лимит 4096 UTF-16, остановка pending перед финальным обычным сообщением и
  cleanup на cancel/next run/reconcile; тесты 393 + 1 doctest, schema v6 без изменений
  (Issue #48).
- 2026-12-29 — Phase 3.4 live redeploy на целевой хост (main `33445d4`: binary SHA256, текущие
  units, SQLite v3→v6, startup/health/menu/model-catalog smoke с mock provider; временный стек
  остановлен, units disabled; interactive live smoke и production decisions открыты), санитизированный
  отчёт `docs/isolation/2026-12-29-live-redeploy-3.4.md` (Issue #46).
- 2026-12-29 — Phase 3.4b: `/models`, `/model <provider/model>` и строка `Model:` в `/status`
  (завершает Phase 3.4; schema остаётся v6), тесты и документация (Issue #44, PR #45).
- 2026-12-29 — Phase 3.4a: trusted project/session context (`/projects`, `/project <name>`,
  `/sessions`, `/resume <session-id>`, selected-project `/new`/auto-create, richer `/status`,
  schema v6), тесты и документация (Issue #42, PR #43).
- 2026-12-29 — Phase 3.2: OpenCode forms/questions (option buttons, multi-field durable state,
  free-text answers, Cancel/expiry `cancel_form` once, settlement events, reconcile cleanup,
  schema v5), тесты и документация (Issue #40, PR #41).

## Блокеры

- Блокеров для разработки нет; обязательной незавершённой работы по изображениям/albums/PDF
  нет.
- P1.7 host execution выполнен: на хосте release из main `d1f1e43`/schema v10, `ghost-linkd`
  enabled+active sole poller, `opencode` enabled+active, локальный bridge inactive+disabled,
  legacy `49374` остановлен; P1.5/P1.6 manual smoke завершены в P1.7 pilot. Открытые этапы:
  P1.8 security gate (I1–I15) и P2.1–P2.3.
- Известный fallback caveat (не блокер текущей работы): owner-local fallback script (вне
  репозитория, disabled/no autostart) требует перенаправления собственного OpenCode
  service/session config с остановленного legacy local port на `4096` либо вывода из
  эксплуатации перед использованием fallback; держать основной `ghost-linkd` active.
- Production readiness (caveats, не блокеры):
  - Target host (2027-01-02, P1.7): release из main `d1f1e43` (binary SHA256
    `a71f5246eaba2f9755a88e7e38e7bf041484ae2dd0ffa125cf30d60972b9e273`), SQLite schema v10
    (v9→v10), verified pre-v10 backup `/var/lib/ghostlink/ghost-link.db.pre-v10.bak`,
    root-only backups `/var/backups/ghostlink-4/` (`pre-p17-20270102-1600`). Final state:
    `ghost-linkd.service` enabled+active sole poller, `opencode.service` enabled+active на
    loopback `127.0.0.1:4096`, owner local `ghostlink-telegram-bridge.service`
    inactive+disabled, legacy user-local OpenCode на `49374` stopped/decommissioned; owner TUI
    wrapper вне репозитория направлен на `4096`, owner TUI session мигрирована, `/resume`
    привязал приватный чат к той же сессии (switch marker + Resumed), режим `pult`; voice
    disabled/отложен (без `[voice]`), model `opencode-go/deepseek-v4.1-flash` не менялась,
    `--auto`/10-rule baseline/hardening не менялись. Отчёт:
    `docs/isolation/2027-01-02-p17-cutover-reboot.md`. P1.8 security gate и P2.1–P2.3 pending;
    destructive rollback rehearsal в production не выполнялся (backup verified, procedure и
    `--expected-schema 9` проверены). Детали: отчёт P1.7 и этот PR.
  - Ранее (2027-01-02, P0.1, историческая запись): deployed media release из main `f5d64a4`,
    SQLite schema
    v9; albums/PDF live-verified (альбом 2 изображения; PDF 622 байта, извлечено 47 символов;
    outbox delivered); voice live gate не завершён и отложен владельцем — конфиг возвращён к
    pre-media без `[voice]`, voice disabled, локальный TUI bridge восстановлен active;
    `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive (hybrid manual).
    Детальный отчёт: `docs/isolation/2027-01-02-media-albums-pdf-live.md` (Issue #102,
    docs-only PR).
  - Ранее (2026-12-31): deployed binary из main `4b5f4a1` (`ghost-linkd` SHA256
    `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; root-only backups
    `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` и
    `/var/backups/ghostlink-4/ghost-link.db.pre-v9`), SQLite schema v9 (v8→v9 с сохранением
    строк; pre counts inbox 62, chat_state 1, runs 22, pending_actions 10, pending_forms 3,
    queued_prompts 0, outbox 50, runtime_state 3; active runs 0; `quick_check` ok до/после;
    nullable `attachment_json` columns present). Installed `ghost-linkd.service` (`Type=notify`/
    `WatchdogSec=60`, `ProtectHome=read-only`; backup unit
    `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`) и `opencode.service`
    (`Type=simple`, `SuccessExitStatus=143`, применён/проверен 2026-12-31 в Issue #82; backup
    `/var/backups/ghostlink-4/opencode.service.pre-success-exit`). `ProtectHome=read-only` нужен
    для trusted project paths под `/home`; `/home` non-writable, OS permissions/ACLs защищают
    owner home/SSH/non-trusted файлы (у `ghostlink` только `x` traversal), остальные
    hardening-строки без изменений. Production configuration 2026-12-31 (Issue #74, PR #75):
    OpenCode Go `opencode-go/deepseek-v4.1-flash`, mock удалён, 10-rule baseline permissions без
    изменений; OAuth credential в agent-owned `/var/lib/opencode/data/opencode/opencode.db`
    (`0600` в `0700`); текущий тестовый бот-токен оставлен без ротации; 8 trusted projects
    (7 из корня проектов владельца + test project) с traversal/recursive/default ACLs,
    `ghostlink:x` и scoped `safe.directory`; известен cold-start `/api/model` (0 до первого
    session/warm-up). Hybrid enablement: `opencode.service` enabled+active (`127.0.0.1:4096`,
    OpenCode 2.7.0; health 401), `ghost-linkd.service` disabled+inactive (ручной старт с handoff),
    локальный Telegram TUI bridge active и владеет ботом по умолчанию; после image live window
    bridge восстановлен active. Отчёты: `docs/isolation/2026-12-30-live-redeploy-4.md`,
    `docs/isolation/2026-12-31-gate-g4-smoke.md`,
    `docs/isolation/2026-12-31-production-configuration.md`,
    `docs/isolation/2026-12-31-production-validation.md`,
    `docs/isolation/2026-12-31-image-attachments-live.md`.
  - Issue #33 image attachments завершены, задеплоены и live-verified 2026-12-31 (main `4b5f4a1`,
    PR #84 merged, Issue #33 closed, schema v9): локальный TUI bridge владельца
    (вне репозитория) live-verified в обе стороны (Telegram→TUI фото/image documents JPEG/PNG/
    WebP ≤10 MiB с caption/fallback, magic/limits, `files` data URL, live image дошёл до
    TUI/OpenCode и модель его увидела, логи `image forwarded`/`tui_skipped_origin` без echo,
    16 loopback tests; TUI→Telegram `sendPhoto` multipart с HTML-escaped caption + italic
    signature, до 4 изображений/10 MiB, canonical names, live image доставлен с caption/
    signature без echo, 15 reverse loopback tests, всего 31; backups
    `.bak-2026-12-31-images`/`.bak-2026-12-31-reverse-images`; service active, NRestarts 0,
    perms сохранены, логи без content/secrets). GhostLink bot live-verified с реальным OpenCode
    Go provider: synthetic caption `Опиши изображение одним предложением`, `image attachment
    downloaded and validated mime="image/jpeg" bytes=5418`, `image prompt accepted by OpenCode
    run_id=23`, реальный ответ модели через durable outbox (`outbox_id=51 kind="html"
    purpose="final_answer" attempts=1`), реальный `shell` permission Once (`decision="once"
    context="permission once callback"`); journal leak scan 0 base64/data URL; SQLite metadata only
    (inbox metadata 1, pending/queued 0, base64/data URL `[0,0,0]`); cleanup
    `clean_shutdown=1`, active runs 0, outbox 51 rows all done, schema v9; финальные состояния
    `opencode.service` enabled+active (4096 health 401), `ghost-linkd.service` disabled+inactive
    (hybrid manual), локальный bridge active; host config/hardening не менялись, `/etc` не
    менялся. Ограничения: одно изображение на Telegram-сообщение (albums/media groups не
    группируются), ≤10 MiB, только JPEG/PNG/WebP; без voice/PDF/других документов; outbound bot
    reports text/emoji (без bot image attachments); bridge TUI→Telegram до 4 изображений,
    daemon — один attachment; live-проверка синтетическая/ограниченная, full production
    readiness не заявлена. Отчёт: `docs/isolation/2026-12-31-image-attachments-live.md`.
  - Ранее 2026-12-31 final production validation (Issue #78, PR #79, main `ac8570f`, deployed
    `53d9304`/schema v8 — историческая запись; позже в тот же день обновлён до `4b5f4a1`/schema
    v9): `systemd-analyze verify`, `--check-config` как `ghostlink` и старт с 8 проектами
    прошли; реальный OpenCode Go flow (`/help` с `/variant <name>`, `/projects` 8 проектов,
    `/models` 42 модели включая `opencode-go/deepseek-v4.1-flash`, `/variant max`/`turbo`/
    `default` и `/model ...#high`, synthetic prompt `GHOSTLINK_REAL_OK`, permission Once flow для
    `printf 'ghostlink-real-permission-ok\n'` с outbox delivery `attempts=1`); `systemd-inhibit`
    honest denial (`exit_code=Some(1)`, без sleep lock, hardening не ослаблен). Cleanup:
    `clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted, outbox 50 rows all done,
    `queued_prompts` 0, `quick_check=ok`, schema v8; permissions/credentials/config не менялись.
  - Gate G4 live verification завершена 2026-12-31: interactive owner-driven live Telegram smoke
    (context/models, streaming draft + outbox final, `/cancel`, native draft Stop, permission
    Once/Deny, form option/Cancel, stale Discard, >24h gap notice), sleep/wake recovery и live
    `systemd-inhibit` probe с honest denial. Не нажаты live отдельно stale Send anyway, reconcile и
    outbox 429 retries — покрыты automated tests.
  - Follow-ups / remaining: `systemd-inhibit` политика принята — honest denial (`exit_code=Some(1)`,
    без sleep lock, runs не затронуты, hardening не ослаблен), без широкого polkit-исключения;
    опциональное будущее узкое polkit-изменение требует security review + live verification.
    `SuccessExitStatus=143` добавлен в шаблон `deploy/systemd/opencode.service` (Issue #80),
    применён и проверен на целевом хосте 2026-12-31 (Issue #82; root-only backup
    `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze verify`
    прошёл, stop `inactive`/`Result=success`/`ExecMainStatus=143`, start active+enabled, health
    HTTP 401); Issue #80 follow-ups закрыты полностью. `ghost-linkd` disabled/manual по
    hybrid-дизайну. Issue #33 завершён и закрыт; обязательной работы по изображениям нет;
    maintenance/hybrid health и post-change verification — регулярная практика (read-only
    `scripts/health-check.py` добавлен в Issue #87 и смержен в main `e8be5f4`; owner +
    privileged read-only host checks прошли, SQLite открывалась только `mode=ro`, host state не
    менялся; DB failure/leak сценарии покрыты unit-тестами); ADR-0006 (albums/PDF/voice) принят,
    albums/PDF/voice реализованы и смержены в main `f5d64a4` (PR #96/#97/#98), локальный
    TUI bridge parity выполнен оперативно вне репозитория (Issue #99, без repo code changes);
    P0.1 deploy/live verification выполнен на release `f5d64a4` (schema v9): albums/PDF
    live-verified, voice live gate не завершён и отложен владельцем (конфиг возвращён к
    pre-media без `[voice]`, voice disabled); детальный отчёт:
    `docs/isolation/2027-01-02-media-albums-pdf-live.md` (Issue #102, PR #127, main `4eec820`);
    следующие шаги — local-admin P1.7 execution с P1.5/P1.6 manual smoke (repository readiness
    Issue #128), P1.8 security gate и P2.1–P2.3 (см. `NEXT.md`); optional Phase 5
    Cloudflare heartbeat остаётся optional/not implemented; иные новые features (outbound bot
    media, video и т.п.) требуют отдельного Issue/ADR + security review без scope creep. Полная production readiness не заявлена сверх проверенного.

## Открытые решения

- Архитектурные решения D1–D4 приняты; production-решения 2026-12-31 (провайдер, токен,
  hybrid enablement, trusted projects, `ProtectHome=read-only` unit fix, final production
  validation) применены. Политика `systemd-inhibit` принята как honest denial (Issue #80);
  `SuccessExitStatus=143` добавлен в repo template, применён и проверен на целевом хосте
  2026-12-31 (Issue #82; backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`);
  Issue #80 follow-ups закрыты полностью; Issue #33 image attachments завершены, задеплоены
  (`4b5f4a1`/schema v9) и live-verified 2026-12-31 (отчёт
  `docs/isolation/2026-12-31-image-attachments-live.md`); ADR-0006 (albums/PDF/voice) принят
  2026-12-31 (Issue #91), реализация смержена в main `f5d64a4` (PR #96/#97/#98), P0.1
  deploy/live verification albums/PDF выполнен, voice live gate отложен владельцем
  (disabled); P0.1 отчёт опубликован:
  `docs/isolation/2027-01-02-media-albums-pdf-live.md` (Issue #102, PR #127, main `4eec820`);
  P1.7 host execution выполнен 2027-01-02 (release `d1f1e43`/schema v10, cutover, fallback и
  reboot smoke; отчёт `docs/isolation/2027-01-02-p17-cutover-reboot.md`); `ghost-linkd.service`
  enabled+active sole poller, `opencode.service` enabled+active, локальный bridge
  inactive+disabled, legacy `49374` остановлен; P1.8 security gate и P2.1–P2.3 остаются
  открытыми шагами; голос disabled/отложен, модель не менялась; fallback caveat (legacy target
  config) — в разделе «Блокеры»; optional Phase 5 Cloudflare heartbeat остаётся
  optional/not implemented. Открытых архитектурных решений нет; оставшиеся optional/backlog
  пункты — в разделе «Блокеры»:
  - D1 — собственный Rust-демон `ghost-linkd`, без adopt/fork
    ([ADR-0003](docs/adr/0003-build-custom-rust-daemon.md)).
  - D2 — прямой OpenCode V2 HTTP API (пин 2.7.0), Open WebUI исключён
    ([ADR-0004](docs/adr/0004-direct-opencode-api-backend.md)).
  - D3 — outbound-only long polling для Telegram
    ([ADR-0005](docs/adr/0005-telegram-long-polling-transport.md)).
  - D4 — Rust, последний стабильный Rust (1.101.0), edition 2024
    ([ADR-0002](docs/adr/0002-toolchain-and-dependency-policy.md)).
