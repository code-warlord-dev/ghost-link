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
TUI bridge активен. Full production readiness не заявлена: остаются follow-ups ниже. Ближайшие
шаги (1–3):

1. **[Follow-ups / systemd] Принять решения и при необходимости применить
   `SuccessExitStatus=143` для чистого stop `opencode.service` и политику `systemd-inhibit`.**
   Решить, добавлять ли `SuccessExitStatus=143` в `deploy/systemd/opencode.service` (сейчас
   `systemctl stop` даёт exit 143/`failed` до `reset-failed`), и выбрать между honest denial и
   узким polkit-разрешением для hardened `ghostlink`; hardening не ослаблять. Готово, когда: оба
   решения зафиксированы в docs/STATE, при изменении unit/polkit выполнены root-only backup,
   `systemd-analyze verify` и проверка на целевом хосте (clean stop и manual inhibit), hardening
   сохранён, а документация согласована.

2. **[Maintenance / ops] Поддерживать hybrid-режим и актуальность real-provider
   smoke/re-validation checklist.** Мониторить состояние (`opencode.service` enabled+active,
   `ghost-linkd.service` disabled/manual, локальный bridge active; один poller на bot token) и
   обновлять checklist реальной проверки при изменении provider/credentials (OpenCode Go model,
   `opencode auth import --standalone`, 10-rule baseline, 8 trusted projects/ACLs). Готово, когда:
   состояние units/bridge и handoff-правила подтверждены, а docs/runbook/checklist отражают
   актуальные provider/credential/unit изменения без секретов и приватных имён/путей.

3. **[Issue #33 + backlog] Держать Issue #33 и оставшиеся follow-ups в backlog без расширения
   scope.** Сохранять Issue #33 (image attachments), `SuccessExitStatus=143`, политику
   `systemd-inhibit` и hybrid manual `ghost-linkd` отслеживаемыми с явным приоритетом; не
   расширять scope Phase 4/Phase 5 без отдельного Issue. Готово, когда: Issue #33 и follow-ups
   остаются в backlog, новые задачи не добавлены в текущий этап без отдельного Issue, а
   docs/STATE/NEXT/CHANGELOG согласованы между собой.
