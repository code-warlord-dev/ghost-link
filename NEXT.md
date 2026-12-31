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
TUI bridge активен. Issue #80 закрыл решения по systemd follow-ups: `SuccessExitStatus=143`
добавлен в шаблон `deploy/systemd/opencode.service` (применение/проверка на целевом хосте ещё
pending), политика `systemd-inhibit` принята как honest denial, а Issue #33 (image attachments)
приоритизирован следующим. Full production readiness не заявлена. Ближайшие шаги (1–3):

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

2. **[Maintenance / ops] Применить и проверить `SuccessExitStatus=143` на целевом хосте и
   сохранить hybrid-состояние.** Сделать root-only backup установленного
   `/etc/systemd/system/opencode.service` (по конвенции `/var/backups/ghostlink-4`, `0700`/`0600`,
   root-only), применить шаблон `deploy/systemd/opencode.service` с `SuccessExitStatus=143` без
   ослабления hardening, выполнить `systemctl daemon-reload` и
   `systemd-analyze verify /etc/systemd/system/opencode.service`, затем проверить чистый
   `systemctl stop opencode.service` (`inactive`/`Result=success`, без `reset-failed`) и
   `systemctl start opencode.service` (`enabled`+`active`). Сохранить hybrid-состояние
   (`opencode.service` enabled+active, `ghost-linkd.service` disabled/manual, локальный bridge
   active; один poller на bot token) и синхронизировать docs/STATE/CHANGELOG. Готово, когда:
   установленный unit обновлён с backup, `systemd-analyze verify` проходит, stop даёт чистое
   `inactive`/`Result=success`, start возвращает `enabled`+`active`, hybrid-состояние и
   документация подтверждены без секретов и приватных имён/путей.

3. **[Backlog / follow-ups] Держать оставшиеся follow-ups и optional-политику в backlog без
   расширения scope.** Отслеживать follow-ups Issue #33 и hybrid manual `ghost-linkd` без
   расширения scope; опциональное будущее узкое polkit-исключение для `systemd-inhibit` не
   добавлять без отдельного security review и live verification (текущая принятая политика —
   honest denial). Phase 5 Cloudflare heartbeat остаётся optional и не реализован; не расширять
   scope Phase 4/Phase 5 без отдельного Issue. Готово, когда: follow-ups и optional-политика
   остаются в backlog с явным приоритетом Issue #33, новые задачи не добавлены в текущий этап без
   отдельного Issue, а docs/STATE/NEXT/CHANGELOG согласованы между собой.
