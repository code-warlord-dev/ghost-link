# Documentation

GhostLink's public documentation is written in **English**, the primary language of the repository.
Agent operating files — [`AGENTS.md`](../AGENTS.md), [`STATE.md`](../STATE.md),
[`NEXT.md`](../NEXT.md), and [`.agents/`](../.agents/README.md) — are kept in **Russian**, the working
language of the maintainer and the orchestrator.

## Start here

| Document | What it covers |
| --- | --- |
| [Architecture](architecture.md) | Target components, data flows, persistence, failure semantics, accepted decisions. |
| [Roadmap](roadmap.md) | Phases, gates, and exit criteria from research to release. |
| [Future product ideas backlog](backlog.md) | Non-binding, not implemented owner ideas for after the ADR-0007 cutover; no accepted scope. |
| [Security model](security.md) | Assets, trust boundaries, threat controls, invariants, review triggers. |
| [Configuration](configuration.md) | TOML schema, validation rules, CLI usage, logging policy, secret separation. |
| [Isolation](isolation.md) | OS users, filesystem layout, systemd units, ACLs, target-host verification, Gate G1 status. |
| [Operator runbook](runbook.md) | "Bot is silent" triage, read-only hybrid/cutover health checks, P1.7 cutover/fallback/rollback operations, credential/config hygiene, and safety rules. |
| [Target-host Gate G1 verification](isolation/2026-12-29-target-host-verification.md) | Phase 1.2 target-host OS-user/ACL/systemd isolation evidence and Gate G1 closure. |
| [Live Phase 3.4 redeploy](isolation/2026-12-29-live-redeploy-3.4.md) | Phase 3.4 target-host binary/unit update, schema v3→v6 migration, startup smoke, model catalog warm-up, and remaining production items. |
| [Live Phase 4 redeploy and Gate G4 technical smoke](isolation/2026-12-30-live-redeploy-4.md) | Phase 4 target-host binary/unit update, schema v6→v8 migration, notify/watchdog/crash/restart/graceful-stop technical smoke, and remaining production items. |
| [Gate G4 live smoke](isolation/2026-12-31-gate-g4-smoke.md) | Interactive owner-driven Telegram smoke, sleep/wake recovery, honest `systemd-inhibit` denial, cleanup, and follow-up status. |
| [Production configuration applied](isolation/2026-12-31-production-configuration.md) | OpenCode Go provider/model, OAuth credential import, token decision, hybrid systemd enablement, trusted project ACLs, and follow-up status. |
| [Final production validation](isolation/2026-12-31-production-validation.md) | Deployed `53d9304` binary, `ProtectHome=read-only` unit fix, real-provider `/variant`, prompt, and permission validation, cleanup, and follow-up status (earlier state; later updated to `4b5f4a1`/schema v9). |
| [Image attachments deploy and live verification](isolation/2026-12-31-image-attachments-live.md) | Deployed `4b5f4a1` binary/schema v9, v8→v9 migration, local TUI bridge images both directions, real-provider bot photo + permission Once, metadata-only DB/logs, cleanup, final state, and limits. |
| [Media albums and PDF deploy and live verification](isolation/2027-01-02-media-albums-pdf-live.md) | Earlier P0.1 deploy of `f5d64a4`/schema v9: albums and PDF live-verified, `pdftotext` verified, voice postponed/disabled after failed probe and config revert. |
| [P1.7 host cutover, fallback, and reboot](isolation/2027-01-02-p17-cutover-reboot.md) | Deployed `d1f1e43`/schema v10, pilot manual smoke (P1.5/P1.6), cutover final state (sole `ghost-linkd`, bridge disabled, legacy `49374` retired, owner TUI→`4096`), fallback safeguards/smoke, reboot health checks, rollback readiness; P1.8/P2 pending. |
| [Hybrid read-only health check](isolation/2026-12-31-hybrid-health-check.md) | Owner read-only checks of hybrid services, bridge, and OpenCode 401 JSON health plus privileged `mode=ro` SQLite checks (schema 9, `quick_check`, aggregates/metadata); no host mutation. |
| [Bubblewrap sandbox verification](isolation/2026-12-29-bubblewrap-sandbox.md) | Phase 1.2 dev-sandbox isolation and OpenCode 2.7.0 baseline evidence. |
| [Secrets](secrets.md) | Credential inventory, local and production storage, rotation, leak response. |
| [Repository settings](repository-settings.md) | Rulesets, required checks, merge policy, labels, security features. |
| [ADRs](adr/README.md) | Accepted architecture decisions and the record template. |
| [API spikes](spikes/README.md) | How time-boxed research and sanitized fixtures are stored; includes the [OpenCode 2.7.0 API spike](spikes/2026-12-29-opencode-v2.7.0-api/README.md). |
| [Contributing](../CONTRIBUTING.md) | Issues, branches, commits, PR flow, local checks, definition of done. |
| [Security policy](../SECURITY.md) | How to report a vulnerability privately. |

## Source planning notes (Russian)

These files are the original working notes kept verbatim for provenance:

- [Development plan](<./Telegram-пульт для локального AI-агента план разработки.md>) — the revised
  phase plan that the canonical roadmap and architecture are based on.
- [Earlier architecture proposal](<./Архитектурный план.md>) — the first Cloudflare Workers + Open
  WebUI concept, including its later revision toward OpenCode. Several of its assumptions were
  corrected by the development plan.

The source notes are **not normative** where they differ from the documents above. They use the old
working name `tg-agentd` and earlier architecture ideas (a Cloudflare Worker webhook, Open WebUI as
the hub). The current target is `ghost-linkd` with outbound-only long polling and a direct OpenCode
V2 HTTP API adapter, as recorded in the accepted ADRs ([ADR-0002](adr/0002-toolchain-and-dependency-policy.md)
to [ADR-0005](adr/0005-telegram-long-polling-transport.md)).

## Documentation rules

- Public documents, templates, code comments, commit messages, and PR/issue text are written in English.
- Public behavior and security invariants must match [Security model](security.md); if a change
  alters a decision, add or update an ADR in [`docs/adr/`](adr/README.md).
- No real secrets, tokens, passwords, private message contents, or personal user IDs in examples,
  fixtures, or screenshots. Use `.env.example`-style placeholders.
- Relative links are preferred so documents render correctly in forks.
