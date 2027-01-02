# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `0a3cf7e`: P1.4 pult/bridge modes и Telegram prompt marker (Issue #121, PR #122,
merge `0a3cf7e`), ранее P1.3 scoped command-menu lifecycle (Issue #119, PR #120, `60c92a1`),
P1.2 ingress rate limits/I15 (Issue #117, PR #118, `7643024`), P1.1 schema v10 (Issue #109,
PR #112, `51a4884`), P0.3 flaky SSE fix (PR #108), ADR-0007 (Issue #105, PR #106), запрет смены
моделей в `AGENTS.md` (Issue #103, PR #104), гайд Issue #100 (PR #101) и media-изменения
ADR-0006: Issue #93 albums (PR #96), Issue #94 PDF (PR #97), Issue #95 opt-in voice (PR #98,
`f5d64a4`), schema v9 без миграции; смержены ADR-0006, spike #88, health-check #87, image
attachments #33. Issue #123 (P1.5 bounded reverse TUI→Telegram mirror, ветка
`feat/123-reverse-mirror`, base `0a3cf7e`) реализовал optional `[bridge]` config/defaults/
bounds/`instance_label`, OpenCode `files`/`archived` parse с redacted Debug, Telegram
`send_photo`, `ghost-linkd::mirror` shared control/worker с session-aware `bridge_cursors`
bootstrap/resume/reset/restart, bounded user text/images с HTML escape/chunking/подписью/
caption budget, echo/assistant skip, exact project/session availability check + one static
pause notice + resume только через successful `/resume`/`/new`/`/mode` hook, backoff 1/2/4/8/15s,
global `max_concurrent_mirrors`, bounded shutdown join, live `/status`/`/help` состояния
`Mirror: disabled|active|paused: session unavailable`, daemon composition и тесты; документация
(architecture/configuration/runbook с mandatory manual smoke checklist/security/isolation/
roadmap/README/example config) обновлена. PR открывается/ожидает 5 зелёных CI и ревью, merge не
выполнен. Хост не задеплоен и остаётся `f5d64a4`/schema v9 (включая rate limits, menu lifecycle,
bridge modes и reverse mirror); P1.5 manual mirror smoke обязателен до cutover и ещё не выполнен.
Локальный TUI bridge active, `opencode.service` enabled+active, `ghost-linkd.service`
disabled/inactive (hybrid manual); voice disabled/отложен. Issue #102 (P0.1 detailed report)
остаётся открытым. Phase 5 Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P1.6 aliases and switch markers]** После merge PR Issue #123 (5 зелёных CI + ревью)
   реализовать отдельным Issue/PR P1.6 по ADR-0007 §7: `/alias <name>`,
   `/alias <name> <session-id>`, `/aliases`, `/unalias <name>`, `/resume` (alias or session
   ID), `/sessions` labels, exact trusted-project validation before save/resolve, и один
   informational switch marker через durable outbox на успешные `/project`/`/resume`/`/new`/
   mode/bound-session changes; без model/prompt marker leakage.

2. **[P0.1 report #102]** Оформить детальный отчёт P0.1 отдельным docs PR (Issue #102 остаётся
   открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/disabled).

3. **[P1.7 cutover/deploy и manual mirror smoke]** Провести отдельный local-admin deploy
   schema v10/rate limits/menu/bridge modes/reverse mirror, затем обязательный P1.5 manual
   mirror smoke по checklist в `docs/runbook.md`, P1.7 cutover/fallback safeguards (включая
   fallback clear меню и single-poller safeguards), P1.8 security gate (I1–I15), P2.1–P2.3 по
   ADR-0007; без scope creep, model-смен, voice-включения и ослабления hardening; хост до этого
   остаётся `f5d64a4`/schema v9.
