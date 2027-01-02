# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `60c92a1`: P1.3 scoped command-menu lifecycle (Issue #119, PR #120, merge
`60c92a1`), ранее P1.2 ingress rate limits/I15 (Issue #117, PR #118, merge `7643024`) и P1.1
schema v10 (Issue #109, PR #112, merge `51a4884`), P0.3 flaky SSE fix (PR #108), принятый
ADR-0007 (Issue #105, PR #106), запрет смены моделей в `AGENTS.md` (Issue #103, PR #104), гайд
Issue #100 (PR #101) и media-изменения ADR-0006: Issue #93 albums (PR #96, `1a1650f`), Issue #94
PDF (PR #97, `1ef394a`), Issue #95 opt-in voice (PR #98, `f5d64a4`), schema v9 без миграции;
смержены ADR-0006, spike #88, health-check #87, image attachments #33. Issue #121 (P1.4
pult/bridge modes and Telegram prompt marker, ветка `feat/121-bridge-mode`) реализовал строгий
`/mode` в core, menu `/mode`, pult/bridge routing в `ghost-linkd` (bridge no-session static
`/resume`/`/new` без download/backend/session/run, bridge bound session через существующий pipeline
с транзиентным `└─ Отправлено из Telegram` в конце text/image/album/PDF/voice prompt, mode-at-
dispatch для queued/stale/busy, durable outbox/perms/forms как pult), `/status`/`/help` с Mode/
Project/Session/Mirror placeholder (`MirrorState::placeholder`, P1.5 заменит на live state),
тесты и документацию; PR открывается/ожидает 5 зелёных CI и ревью, merge не выполнен. Хост не
задеплоен и остаётся `f5d64a4`/schema v9 (включая rate limits, menu lifecycle и bridge modes);
локальный TUI bridge active, `opencode.service` enabled+active, `ghost-linkd.service`
disabled/inactive (hybrid manual); voice disabled/отложен. Issue #102 (P0.1 detailed report)
остаётся открытым. Phase 5 Cloudflare heartbeat optional/not implemented.

Ближайшие шаги (1–3):

1. **[P1.5 reverse mirror]** После merge PR Issue #121 (5 зелёных CI + ревью) реализовать
   отдельным Issue/PR P1.5 по ADR-0007 §3: session-aware `bridge_cursors` с bootstrap без
   истории, bounded user text/images (JPEG/PNG/WebP, ≤4 ≤10 MiB, magic), configured
   `instance_label`, echo skip, pause/session-unavailable handling, bounded poll/backoff/
   concurrency config и static logs; заменить `MirrorState::placeholder` на live active/paused;
   обязательный manual smoke до cutover.

2. **[P1.6 aliases and switch markers]** Реализовать отдельным Issue/PR P1.6 по ADR-0007 §7:
   `/alias <name>`, `/alias <name> <session-id>`, `/aliases`, `/unalias <name>`, `/resume`
   (alias or session ID), `/sessions` labels, exact trusted-project validation before save/
   resolve, and one informational switch marker through durable outbox on successful
   `/project`/`/resume`/`/new`/mode/bound-session changes; no model/prompt marker leakage.

3. **[P0.1 report #102]** Оформить детальный отчёт P0.1 отдельным docs PR (Issue #102 остаётся
   открытым; albums/PDF live-verified на `f5d64a4`, voice postponed/disabled). Затем P1.7
   cutover/fallback safeguards (включая fallback clear меню), deploy schema v10/rate limits/
   menu/bridge modes, P1.8 security gate, P2.1–P2.3 по ADR-0007; без scope creep, model-смен и
   ослабления hardening.
