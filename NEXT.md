# NEXT — GhostLink

Обновлено: 2026-12-31
Issue #33 (входящие image attachments) завершён, задеплоен и live-verified 2026-12-31: PR #84
смержен в main `4b5f4a1`, release `ghost-linkd` (SHA256
`32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) установлен на целевом
хосте с SQLite schema v9 (миграция v8→v9 с сохранением строк; root-only backups
`/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` и
`/var/backups/ghostlink-4/ghost-link.db.pre-v9`). Локальный TUI bridge владельца (вне
репозитория) live-verified для изображений в обе стороны (Telegram→TUI фото/image documents
JPEG/PNG/WebP ≤10 MiB; TUI→Telegram `sendPhoto` до 4 изображений/10 MiB с escaped caption +
italic signature; без echo; 31 loopback test), GhostLink bot live-verified с реальным OpenCode
Go provider (фото → OpenCode → ответ через durable outbox + реальный `shell` permission Once;
SQLite metadata only, 0 base64/data URL в journal). Финальное состояние: `opencode.service`
enabled+active (health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), локальный
TUI bridge active, schema v9; Issue #33 closed. Ограничения: одно изображение на
Telegram-сообщение, ≤10 MiB, только JPEG/PNG/WebP; albums не группируются, нет voice/PDF/других
документов и outbound bot image attachments; bridge TUI→Telegram до 4 изображений, daemon —
один attachment. Отчёт: `docs/isolation/2026-12-31-image-attachments-live.md`. Обязательной
незавершённой работы по изображениям нет. Issue #87 (`feat/87-hybrid-health-check`, PR ожидает CI/
ревью) добавил read-only `scripts/health-check.py` (systemd/hybrid bridge/OpenCode 401 JSON и
опциональные read-only SQLite checks) и отчёт
`docs/isolation/2026-12-31-hybrid-health-check.md`; на целевом хосте owner read-only проверка
прошла 5/5 PASS (exit 0); privileged read-only DB check из local admin контекста также прошёл
(`mode=ro`, exit 0): schema 9, `quick_check` ok, `clean_shutdown` consistent, active runs 0,
outbox pending/sending 0, attachment metadata rows 1 / base64-data URL patterns 0; без записи в БД
и изменений host state; DB failure/leak сценарии покрыты unit-тестами. Ближайшие шаги (1–3):

1. **[Maintenance / ops] Поддерживать hybrid-состояние, health checks и post-change
   верификацию.** Read-only tool `scripts/health-check.py` добавлен и операционен (Issue #87,
   PR ожидает CI/ревью; отчёт `docs/isolation/2026-12-31-hybrid-health-check.md`): запускать
   `python3 scripts/health-check.py` как owner (или `--json`) для проверки `opencode.service`
   (enabled+active), `ghost-linkd.service` (disabled/inactive, ручной старт только после handoff
   локального bridge), активного локального Telegram TUI bridge, hybrid single-poller правил и
   unauthenticated `http://127.0.0.1:4096/api/info` → HTTP 401 JSON. Опциональные DB checks —
   только read-only через
   `sudo python3 scripts/health-check.py --skip-bridge --db /var/lib/ghostlink/ghost-link.db`
   (schema 9, `PRAGMA quick_check`, `clean_shutdown`, агрегатные counts, отсутствие base64/data
   URL в metadata); DB check выполнен read-only на хосте 2026-12-31 (все PASS/SKIP, exit 0;
   schema 9, `quick_check` ok, `clean_shutdown` consistent, active runs 0, outbox pending/sending
   0, metadata rows 1 / base64-data URL patterns 0; SQLite только `mode=ro`, host state не
   менялся), failure/leak сценарии покрыты unit-тестами. После любых изменений
   units/config/binary выполнять `systemd-analyze verify`, handoff, clean
   stop/start `opencode.service` и санитизированные journal/health checks без ослабления
   hardening. **Готово, когда:** подтверждены актуальные состояния units/bridge и health,
   schema v9 проверена read-only/SQLite checks (где применимо), post-change проверки (если
   что-то менялось) пройдены и задокументированы без секретов/приватных данных, hybrid-режим и
   hardening сохранены.

2. **[Optional next scope] Любой новый scope — только после отдельного Issue/ADR и security
   review.** Phase 5 Cloudflare heartbeat остаётся optional и не реализован; любые новые
   возможности (например voice, multi-image albums, outbound bot images, PDF/other documents)
   требуют отдельного Issue/ADR, security review и явного решения владельца — не расширять
   текущий этап самовольно. **Готово, когда:** для Phase 5 или иной новой возможности есть
   отдельный согласованный Issue/ADR с scope и security review (или она явно остаётся
   optional/нереализованной), а текущие docs/STATE/NEXT/CHANGELOG не содержат ложных обещаний
   реализованного.

3. **[Backlog / follow-ups] Держать ограничения Issue #33 и optional-политику в backlog без
   расширения scope.** Отслеживать задокументированные ограничения изображений (одно
   вложение на сообщение, 10 MiB, JPEG/PNG/WebP, без albums/voice/PDF/других документов и
   outbound bot images; bridge TUI→Telegram до 4 изображений) и опциональное будущее узкое
   polkit-исключение для `systemd-inhibit` (текущая принятая политика — honest denial, hardening
   не ослаблять; любое узкое изменение — только с security review и live verification).
   **Готово, когда:** ограничения и optional-политика остаются явно в backlog без scope creep,
   новых задач не добавлено в текущий этап без отдельного Issue, а docs/STATE/NEXT/CHANGELOG
   согласованы между собой.
