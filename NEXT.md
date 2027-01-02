# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий этап: Issue #136 — full-session conversation mirror в Telegram для любой bound-сессии в
обоих режимах `pult` и `bridge` (ADR-0008) и безусловный transient Telegram-origin marker
`└─ Отправлено из Telegram` в обоих режимах. Реализация, тесты и документация (ADR-0008,
security/architecture/configuration/runbook/README/roadmap/isolation/backlog) выполняются в
ветке `feat/136-full-session-mirror` от main `2c0db43`; без изменений schema v10, config,
model/voice/hardening. Host deploy ожидает owner local-admin window. Целевой хост остаётся на
P1.7 release `d1f1e43`/schema v10: `ghost-linkd.service` enabled+active sole poller,
`opencode.service` enabled+active на loopback `127.0.0.1:4096`, owner local
`ghostlink-telegram-bridge.service` inactive+disabled, legacy user-local OpenCode на порту
`49374` остановлен/decommissioned, owner TUI wrapper вне репозитория направлен на `4096`.
P1.5/P1.6 manual smoke завершены в P1.7 pilot (историческое user-only mirror до ADR-0008).
Voice disabled/отложен (без `[voice]`), модель `opencode-go/deepseek-v4.1-flash`, `--auto` и
10-rule baseline/hardening не менялись. Полная production readiness не заявлена. Priority 0
interactive command input UX остаётся backlog после security gate, если не будет отдельного
пере-scoping; multi-backend — backlog only, без реализации и без принятого ADR. Optional Phase 5
Cloudflare heartbeat — optional/not implemented.

Ближайшие шаги (1–3):

1. **[Issue #136 / full-session mirror PR] Провести ревью и merge PR ветки
   `feat/136-full-session-mirror` с полным mirror, marker в обоих режимах, тестами и
   docs/ADR-0008; затем в owner local-admin window выполнить host deploy (без изменений
   schema/config/model/voice/hardening) и обновить sanitized evidence.**
   Готово, когда: PR проверен/смержен, все обязательные проверки зелёные, рабочее дерево чистое,
   host deploy выполнен в local-admin window и зафиксирован sanitized evidence.

2. **[P1.8 security gate] Пройти финальный security gate I1–I15 по ADR-0007 с обязательным
   расширенным review Issue #136/ADR-0008 (assistant mirror, pult active semantics, partial
   assistant wait, origin/pagination bounds, dedupe/echo edges, marker в обоих режимах, log/
   SQLite scans) и repo/host evidence по aliases/switch markers, cutover/fallback safeguards,
   health-check и остальным P1-изменениям.** Зафиксировать sanitized evidence в отчёте/доках; не
   менять hardening, модель, `--auto`/10-rule OpenCode baseline и не включать voice; любые
   находки — отдельными Issue/PR без scope creep.
   Готово, когда: I1–I15 подтверждены актуальными доказательствами без FAIL и без ослабления
   hardening, расширенный mirror review завершён, отчёт/документы синхронизированы, и только
   после этого можно считать P1 cutover security gate завершённым.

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
