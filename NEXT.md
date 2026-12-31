# NEXT — GhostLink

Обновлено: 2026-12-31
Production configuration применён на целевом хосте 2026-12-31 (Issue #74): provider OpenCode Go
`opencode-go/deepseek-v4.1-flash` (mock provider удалён, 10-rule permission baseline без
изменений), OpenCode Go OAuth credential импортирован в agent-owned
`/var/lib/opencode/data/opencode/opencode.db` (`0600` в `0700`), текущий тестовый бот-токен
оставлен без ротации, 8 trusted projects настроены с ACLs и scoped `safe.directory`.
`opencode.service` enabled at boot и active, `ghost-linkd.service` disabled/inactive для ручного
старта с handoff, локальный Telegram TUI bridge владельца active и владеет ботом по умолчанию;
hardening не изменён. Gate G4 live verification завершена 2026-12-31; Phase 4.4, 3.3, 4.3
(4.3a/4.3.1), 4.2, 4.1, Phase 3.4/3.1–3.2 и Phase 1–2 завершены, но full production readiness не
заявлена. Ближайшие шаги (1–3):

1. **[Production validation] Провести bounded manual GhostLink window с реальным OpenCode Go
   provider.** Остановить локальный Telegram TUI bridge, вручную запустить `ghost-linkd.service`
   (unit остаётся disabled), проверить `/status`, `/models` (с учётом cold-start warm-up для
   нового project path) и prompt/permission flow на реальных trusted projects; после окна
   cleanly остановить `ghost-linkd` и восстановить bridge active. Готово, когда: окно выполнено
   с handoff (одновременно работает только один poller), `/status`/`/models`/prompt/permission
   flow подтверждены с реальным провайдером на реальных проектах, после проверки `ghost-linkd`
   остановлен, локальный bridge восстановлен active, cleanup и permissions проверены, результаты
   отражены в docs/STATE без секретов/приватных имён/путей, а full production readiness заявлена
   только при отсутствии открытых замечаний (иначе оставшиеся follow-ups перечислены явно).

2. **[Follow-ups / systemd] Принять решения по `opencode.service` stop exit 143 и
   `systemd-inhibit`.** Решить, применять ли `SuccessExitStatus=143` для чистого stop
   `opencode.service` (сейчас exit 143/`failed` до `reset-failed`), и выбрать между honest denial
   и узким polkit-разрешением для hardened `ghostlink`; hardening не ослаблять. Готово, когда:
   оба решения зафиксированы в docs/STATE, при изменении unit/polkit выполнены root-only backup,
   `systemd-analyze verify` и проверка на целевом хосте (clean stop и manual inhibit), hardening
   сохранён, а документация согласована.

3. **[Issue #33 + backlog] Держать Issue #33 и follow-ups в backlog без расширения scope.**
   Сохранять Issue #33 (image attachments) и production-readiness follow-ups отслеживаемыми с
   явным приоритетом; не расширять scope Phase 4/Phase 5 без отдельного Issue. Готово, когда:
   Issue #33 и follow-ups остаются в backlog, новые задачи не добавлены в текущий этап без
   отдельного Issue, а docs/STATE/NEXT/CHANGELOG согласованы между собой.
