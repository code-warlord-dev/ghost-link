# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий этап: Issue #134 — docs-only PR с отчётом
`docs/isolation/2027-01-02-p17-cutover-reboot.md` и синхронизацией статус-документов после P1.7
host execution на целевом хосте (release из main `d1f1e43`, SQLite schema v10,
cutover/fallback/reboot smoke); PR закрывает Issue #134 и operational Issue #132/#133. Следующий
этап — P1.8 security gate (I1–I15), затем P2.1–P2.3. Хост сейчас: `ghost-linkd.service` enabled+active sole poller,
`opencode.service` enabled+active на loopback `127.0.0.1:4096`, owner local
`ghostlink-telegram-bridge.service` inactive+disabled, legacy user-local OpenCode на `49374`
остановлен/decommissioned, owner TUI wrapper вне репозитория направлен на `4096`. P1.5/P1.6
manual smoke завершены в P1.7 pilot; voice disabled/отложен (без `[voice]`), модель
`opencode-go/deepseek-v4.1-flash`, `--auto`/10-rule baseline и hardening не менялись. Полная
production readiness не заявлена. Priority 0 interactive command input UX остаётся backlog
после security gate, если не будет отдельного пере-scoping; multi-backend — backlog only,
без реализации и без принятого ADR. Optional Phase 5 Cloudflare heartbeat — optional/not
implemented.

Ближайшие шаги (1–3):

1. **[Issue #134 / P1.7 report PR] Провести ревью и merge docs-only PR с отчётом P1.7 и
   синхронизацией статус-документов; PR закрывает Issue #134, а также operational Issue #132
   (fallback safeguards) и #133 (owner TUI wrapper routing на 4096).** Отчёт
   `docs/isolation/2027-01-02-p17-cutover-reboot.md` фиксирует deploy `d1f1e43`/schema v10,
   pilot/cutover/fallback/reboot evidence и caveats; код/config/units/scripts/host в PR не
   меняются.
   Готово, когда: PR проверен и смержен в `main`, Issue #134 и #132/#133 закрыты со ссылкой на
   merge/отчёт, рабочее дерево чистое, обязательные проверки зелёные.

2. **[P1.8 security gate] Пройти финальный security gate I1–I15 по ADR-0007 с обновлёнными
   repo/host evidence по aliases/switch markers (chat/project scoping, exact path validation,
   static errors, marker isolation, log/SQLite scans), cutover/fallback safeguards, health-check
   и остальным P1-изменениям.** Зафиксировать sanitized evidence в отчёте/доках; не менять
   hardening, модель, `--auto`/10-rule OpenCode baseline и не включать voice; любые находки —
   отдельными Issue/PR без scope creep.
   Готово, когда: I1–I15 подтверждены актуальными доказательствами без FAIL и без ослабления
   hardening, отчёт/документы синхронизированы, и только после этого можно считать P1 cutover
   security gate завершённым.

3. **[P2.1–P2.3] После cutover выполнить P2.1 ProtectHome symlink edge-case verification,
   P2.2 подтверждение политики `systemd-inhibit` honest-denial и P2.3 docs/health-check
   cleanup/retirement guarded fallback по ADR-0007.** В рамках P2.3 устранить fallback caveat:
   перенаправить owner-local fallback script OpenCode service/session config на `4096` или
   вывести fallback из эксплуатации (при необходимости отдельный Issue/PR); до этого держать
   основной `ghost-linkd` active.
   Готово, когда: P2.1 symlink edge cases проверены и задокументированы без ослабления
   hardening, P2.2 honest-denial подтверждён без широкого polkit-исключения, P2.3 docs/
   health-check/fallback cleanup завершён (fallback перенаправлен или retired) и статус-доки
   синхронизированы; optional Phase 5 и новые фичи — только через отдельные Issue/ADR/security
   review.
