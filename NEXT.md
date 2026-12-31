# NEXT — GhostLink

Обновлено: 2026-12-31
Daemon-side Issue #33 (входящие image attachments) реализован в репозитории в ветке
`feat/33-image-attachments` (PR к main, schema v9, 562 теста + 1 doctest): allowlisted private
owner может отправить одно фото или JPEG/PNG/WebP image document до 10 MiB с optional caption;
metadata парсится безопасно, download идёт только после admission/dispatch с `getFile`,
валидированным relative path, hard cap 10 MiB, zero-byte rejection и magic-проверкой
(JPEG/PNG/WebP == declared MIME); OpenCode получает transient `files` entry
`data:<mime>;base64,...` (`image.<ext>`), caption становится prompt text (fallback
`Please analyze the attached image.`), unsupported/oversized/invalid media вежливо отклоняются
без OpenCode вызова и авто-повтора, strangers/groups молчат, stale/busy/queued metadata
сохраняется в schema v9 (`attachment_json` в `inbox`/`pending_actions`/`queued_prompts`) без
bytes/base64/логов, image captions не исполняют команды и обходят free-text form routing.
Локальный TUI bridge владельца (вне репозитория) и деплой/проверка на целевом хосте ещё не
выполнены; target host остаётся на ранее задеплоенном schema v8 binary. Предыдущий шаг:
финальная production-валидация с реальным OpenCode Go provider завершена на целевом хосте
2026-12-31 (Issue #78): задеплоен release `ghost-linkd` из main `53d9304`
(SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; backup прежнего
binary `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`), установленный unit переключён на
`ProtectHome=read-only`; `/variant`/prompt/permission flow с реальным провайдером прошли,
cleanup `clean_shutdown=1`; `opencode.service` enabled+active, `ghost-linkd.service`
disabled+inactive, локальный Telegram TUI bridge активен. Issue #80 follow-ups закрыты
полностью (`SuccessExitStatus=143` применён и проверен 2026-12-31, Issue #82; политика
`systemd-inhibit` — принятый honest denial). Full production readiness не заявлена. Ближайшие
шаги (1–3):

1. **[Issue #33 / follow-up] Завершить локальный TUI bridge и целевую проверку изображений.**
   Обновить локальный Telegram TUI bridge владельца вне репозитория
   (`~/.local/bin/ghostlink-telegram-bridge.py`), чтобы фото/скриншоты и image documents
   доходили до TUI владельца; после merge PR и зеленого CI задеплоить schema v9 `ghost-linkd`
   на целевой хост в согласованное окно (handoff локального bridge, backup binary/DB,
   `--check-config`, миграция v8→v9 с сохранением строк, startup/health checks, clean stop),
   проверить вживую owner photo/image document с caption и без, unsupported/oversized отказ,
   stale/busy/queued image при необходимости и отсутствие секретов/контента в journal/БД;
   задокументировать проверку без приватных данных. Готово, когда: владелец отправляет
   изображение в Telegram, оно доходит до GhostLink/TUI и агент отвечает; неподдерживаемые/
   слишком большие изображения вежливо отклоняются; host проверен и отчёт обновлён.

2. **[Maintenance / ops] Поддерживать hybrid-состояние, health checks и post-change
   верификацию.** Периодически проверять `opencode.service` (enabled+active, health
   `http://127.0.0.1:4096/api/info` → HTTP 401 без авторизации), `ghost-linkd.service`
   (disabled/inactive, ручной старт только после handoff локального bridge) и активный локальный
   Telegram TUI bridge; после любых изменений выполнять `systemd-analyze verify`, проверять clean
   stop/start `opencode.service` и санитизированные journal/health checks без ослабления
   hardening. `SuccessExitStatus=143` на целевом хосте уже применён и проверен 2026-12-31
   (backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; stop
   `inactive`/`Result=success`/`ExecMainStatus=143`, start active+enabled, health 401), поэтому
   применять его заново не требуется. Готово, когда: подтверждены актуальные состояния
   units/bridge и health, post-change проверки (если менялись units/config/binary) пройдены и
   задокументированы без секретов/приватных данных, а hybrid-режим и hardening сохранены.

3. **[Backlog / follow-ups] Держать оставшиеся follow-ups и optional-политику в backlog без
   расширения scope.** Отслеживать follow-ups Issue #33 (локальный bridge, host deploy/verify)
   и hybrid manual `ghost-linkd` без расширения scope; опциональное будущее узкое
   polkit-исключение для `systemd-inhibit` не добавлять без отдельного security review и live
   verification (текущая принятая политика — honest denial, hardening не ослаблять). Phase 5
   Cloudflare heartbeat остаётся optional и не реализован; не расширять scope Phase 4/Phase 5
   без отдельного Issue. Готово, когда: follow-ups и optional-политика остаются в backlog с
   явным приоритетом Issue #33 follow-up, новые задачи не добавлены в текущий этап без
   отдельного Issue, а docs/STATE/NEXT/CHANGELOG согласованы между собой.
