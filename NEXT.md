# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `6583ac5`: P1.5 bounded reverse TUI→Telegram mirror (Issue #123, PR #124, merge
`6583ac5`), ранее P1.4 pult/bridge modes и Telegram prompt marker (Issue #121, PR #122,
`0a3cf7e`), P1.3 scoped command-menu lifecycle (Issue #119, PR #120, `60c92a1`), P1.2 ingress
rate limits/I15 (Issue #117, PR #118, `7643024`), P1.1 schema v10 (Issue #109, PR #112,
`51a4884`), P0.3 flaky SSE fix (PR #108), ADR-0007 (Issue #105, PR #106), запрет смены моделей
в `AGENTS.md` (Issue #103, PR #104), гайд Issue #100 (PR #101) и media-изменения ADR-0006:
Issue #93 albums (PR #96), Issue #94 PDF (PR #97), Issue #95 opt-in voice (PR #98, `f5d64a4`),
schema v9 без миграции; смержены ADR-0006, spike #88, health-check #87, image attachments #33.
Issue #125 (P1.6 session aliases and durable switch markers, ветка `feat/125-aliases-markers`,
base `6583ac5`) реализовал строгие `/alias`/`/aliases`/`/unalias` и
`/resume <alias|session-id>` с alias-first резолвом и other-project rejection, exact
trusted-project валидацию до save/resolve (safe session ID, get_session, non-archived, exact
`location.directory`), alias/short labels в `/sessions`/`/status`/`/help`, safe alias/short
replies без путей/титров, и один plain-text durable-outbox switch marker
`─── переключено на <project> / <label> ───` (alias / short ID / none) на успешные `/project`
change, `/resume`, `/new`/automatic pult session creation, actual `/mode` change — с FIFO до
reply, retry/scrub/outbox lifecycle, без marker leakage в prompts/OpenCode/captions/queued/
pending/inbox/logs; обновлены tests и документация (architecture §5.19 и связанные разделы,
configuration, runbook + manual checklist, security additional limits/threat row с I1–I15
preserved, isolation, roadmap, README, STATE/NEXT/CHANGELOG); ADR-0007 не менялся; schema v10
без изменений (существующие `session_aliases` metadata APIs), model/unit/host/voice/deploy не
затронуты. PR открывается/ожидает 5 зелёных CI и ревью, merge не выполнен. Хост не задеплоен и
остаётся `f5d64a4`/schema v9 (включая schema v10, rate limits, menu lifecycle, bridge modes,
reverse mirror и aliases/switch markers); P1.5 manual mirror smoke и P1.6 pilot checklist
обязательны после deploy до cutover и ещё не выполнены. Локальный TUI bridge active,
`opencode.service` enabled+active, `ghost-linkd.service` disabled/inactive (hybrid manual);
voice disabled/отложен. Issue #102 (P0.1 detailed report) остаётся открытым. Phase 5
Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P0.1 report #102]** Оформить детальный отчёт P0.1 отдельным docs PR (Issue #102 остаётся
   открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/disabled).

2. **[P1.7 cutover/deploy и manual mirror/aliases smoke]** Провести отдельный local-admin
   deploy schema v10/rate limits/menu/bridge modes/reverse mirror/aliases+switch markers, затем
   обязательный P1.5 manual mirror smoke и P1.6 pilot checklist (aliases/validation/labels/
   markers/outbox/logs) по `docs/runbook.md`, P1.7 cutover/fallback safeguards (включая fallback
   clear меню и single-poller safeguards); без scope creep, model-смен, voice-включения и
   ослабления hardening; хост до этого остаётся `f5d64a4`/schema v9.

3. **[P1.8 security gate]** Пройти финальный security gate I1–I15 с обновлёнными evidence по
   aliases/switch markers (chat/project scoping, exact path validation, static errors, marker
   isolation, log/SQLite scans), затем P2.1–P2.3 по ADR-0007 (ProtectHome symlink edge cases,
   systemd-inhibit honest-denial policy, docs/health-check cleanup) без ослабления hardening.
