# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `7643024`: P1.2 ingress rate limits/I15 (Issue #117, PR #118, merge `7643024`) и
ранее P1.1 schema v10 (Issue #109, PR #112, merge `51a4884`), P0.3 flaky SSE fix (PR #108),
принятый ADR-0007 (Issue #105, PR #106), запрет смены моделей в `AGENTS.md` (Issue #103, PR #104),
гайд Issue #100 (PR #101) и media-изменения ADR-0006: Issue #93 albums (PR #96, `1a1650f`),
Issue #94 PDF (PR #97, `1ef394a`), Issue #95 opt-in voice (PR #98, `f5d64a4`), schema v9 без
миграции; смержены ADR-0006, spike #88, health-check #87, image attachments #33. Issue #119
(P1.3 command-menu lifecycle, ветка `feat/119-command-menu-lifecycle`) реализовал scoped
`setMyCommands`/`deleteMyCommands` в `ghost-link-tg` (валидация chat ID и команд, token-safe
ошибки), `ghost-linkd::menu` helpers с bounded 5 с best-effort sync/clear и static логами,
startup scoped-меню только для положительных allowlisted owner chats без влияния ошибок на
`READY=1`, graceful-shutdown scoped delete после остановки задач перед `clean_shutdown=1`/exit 0,
тесты и документацию; PR открывается/ожидает 5 зелёных CI и ревью, merge не выполнен. Хост не
задеплоен и остаётся `f5d64a4`/schema v9 (включая rate limits и menu lifecycle); локальный TUI
bridge active, `opencode.service` enabled+active, `ghost-linkd.service` disabled/inactive (hybrid
manual); voice disabled/отложен. Issue #102 (P0.1 detailed report) остаётся открытым. Phase 5
Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P1.4 bridge inbound/`/mode`]** После merge PR Issue #119 (5 зелёных CI + ревью)
   реализовать отдельным Issue/PR P1.4 по ADR-0007 §1/§2: per-chat `pult`/`bridge` (`/mode` в
   allowlisted private chat), bridge inbound через daemon pipeline, `└─ Отправлено из Telegram`,
   static guidance без bound session, outbox final answers, `/status`/`/help` fields, media
   parity и обновление command-menu helper для mode/command-list изменений; без mirror/aliases/
   cutover scope creep и без deploy на хост в этом шаге.

2. **[P1.5 reverse mirror]** Реализовать отдельным Issue/PR P1.5 по ADR-0007 §3: session-aware
   `bridge_cursors` с bootstrap без истории, bounded user text/images (JPEG/PNG/WebP, ≤4 ≤10 MiB,
   magic), configured `instance_label`, echo skip, pause/session-unavailable handling, bounded
   poll/backoff/concurrency config и static logs; обязательный manual smoke до cutover.

3. **[P0.1 report #102]** Оформить детальный отчёт P0.1 отдельным docs PR (Issue #102 остаётся
   открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/disabled). Затем P1.6
   aliases/markers, P1.7 cutover/fallback safeguards (включая fallback clear меню), deploy
   schema v10/rate limits/menu, P1.8 security gate, P2.1–P2.3 по ADR-0007; без scope creep,
   model-смен и ослабления hardening.
