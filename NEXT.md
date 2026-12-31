# NEXT — GhostLink

Обновлено: 2026-12-31
Финальная production-валидация с реальным OpenCode Go provider завершена на целевом хосте
2026-12-31 (Issue #78): задеплоен release `ghost-linkd` из main `53d9304` (SHA256
`9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; backup прежнего binary
`/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`), установленный unit переключён на
`ProtectHome=read-only` (backup прежнего unit
`/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`), `/variant`/prompt/permission
flow с реальным провайдером прошли, cleanup `clean_shutdown=1`, schema v8;
`opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive, локальный Telegram
TUI bridge активен. Issue #80 follow-ups закрыты полностью: `SuccessExitStatus=143` добавлен в
шаблон `deploy/systemd/opencode.service`, применён на целевом хосте и проверен 2026-12-31
(Issue #82; root-only backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`;
`systemd-analyze verify` прошёл, `systemctl stop opencode.service` → `inactive`/`Result=success`/
`ExecMainStatus=143` без `reset-failed`, `systemctl start opencode.service` → `active`/
`Result=success`+`enabled`, unauthenticated `/api/info` → HTTP 401), политика `systemd-inhibit`
принята как honest denial (hardening не ослаблен), Issue #33 (image attachments) приоритизирован
следующим. Full production readiness не заявлена. Ближайшие шаги (1–3):

1. **[Issue #33 / приоритет] Поддержка входящих изображений в Telegram для GhostLink daemon и
   локального TUI bridge.** Реализовать end-to-end приём Telegram photos/image documents в
   `ghost-linkd`: `getFile` + скачивание, проверка MIME/magic/size/count limits, безопасные
   временные файлы `0600` с очисткой, captions как текст промпта, проверка схемы `files` у
   `POST /api/session/{id}/prompt` для OpenCode v2.7.0, защита от дублей/рестартов, отсутствие
   байтов/секретов в логах и БД, молчание для посторонних/групп, mock end-to-end тесты. Обновить
   локальный TUI bridge владельца вне репозитория
   (`~/.local/bin/ghostlink-telegram-bridge.py`), чтобы изображения/скриншоты доходили до TUI;
   обновить docs/STATE/CHANGELOG. Готово, когда: владелец отправляет изображение в Telegram, оно
   доходит до GhostLink/TUI и агент отвечает; неподдерживаемые/слишком большие изображения
   вежливо отклоняются; тесты и документация обновлены.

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
   расширения scope.** Отслеживать follow-ups Issue #33 и hybrid manual `ghost-linkd` без
   расширения scope; опциональное будущее узкое polkit-исключение для `systemd-inhibit` не
   добавлять без отдельного security review и live verification (текущая принятая политика —
   honest denial, hardening не ослаблять). Phase 5 Cloudflare heartbeat остаётся optional и не
   реализован; не расширять scope Phase 4/Phase 5 без отдельного Issue. Готово, когда:
   follow-ups и optional-политика остаются в backlog с явным приоритетом Issue #33, новые задачи
   не добавлены в текущий этап без отдельного Issue, а docs/STATE/NEXT/CHANGELOG согласованы
   между собой.
