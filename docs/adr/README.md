# Architecture Decision Records

An Architecture Decision Record (ADR) captures a decision that is expensive to reverse or that shapes
the system's boundaries: architecture, security invariants, persistence, transport, external
dependencies, or the development process. ADRs describe **why**, not how to use a feature.

## Index

| ADR | Title | Status | Date |
| --- | --- | --- | --- |
| [0001](0001-repository-workflow.md) | Repository workflow and protected `main` | Accepted | 2026-12-29 |
| [0002](0002-toolchain-and-dependency-policy.md) | Toolchain and dependency freshness policy (D4: Rust) | Accepted | 2026-12-29 |
| [0003](0003-build-custom-rust-daemon.md) | Build a custom Rust daemon (D1) | Accepted | 2026-12-29 |
| [0004](0004-direct-opencode-api-backend.md) | Direct OpenCode V2 HTTP API backend (D2) | Accepted | 2026-12-29 |
| [0005](0005-telegram-long-polling-transport.md) | Outbound-only Telegram long polling (D3) | Accepted | 2026-12-29 |
| [0006](0006-media-attachments-albums-pdf-voice.md) | Media attachments for albums, PDF, and voice | Accepted | 2026-12-31 |
| [0007](0007-single-poller-and-bridge-absorption.md) | Single-poller architecture and TUI bridge absorption | Accepted (partially amended by 0008) | 2027-01-02 |
| [0008](0008-full-session-telegram-mirror.md) | Full session conversation mirror to Telegram | Accepted | 2027-01-02 |

## Planning decisions

All four planning decisions are resolved and recorded as accepted ADRs. No planning decision is
open.

| ID | Question | Decision | Status |
| --- | --- | --- | --- |
| D1 | Adopt/fork an existing Telegram bot or build from scratch? | Build our own Rust daemon; borrow UX ideas only, not code. | Accepted — [ADR-0003](0003-build-custom-rust-daemon.md) |
| D2 | Agent backend: direct OpenCode server API or Open WebUI? | Direct OpenCode V2 HTTP API (pinned 2.7.0) through a thin Rust adapter; Open WebUI excluded; ACP is a documented fallback only. | Accepted — [ADR-0004](0004-direct-opencode-api-backend.md) |
| D3 | Transport: long polling or a Cloudflare Worker webhook relay? | Outbound-only long polling; no Cloudflare Tunnel/Worker in the message path. | Accepted — [ADR-0005](0005-telegram-long-polling-transport.md) |
| D4 | Implementation language: Rust, TypeScript, or C#? | Rust, latest stable (1.101.0), edition 2024, freshness policy. | Accepted — [ADR-0002](0002-toolchain-and-dependency-policy.md) |

The next ADR number is **0009**. Do not implement code that contradicts an accepted decision; a
changed decision requires a new ADR that supersedes the old one.

## Creating an ADR

1. Copy [`0000-template.md`](0000-template.md) to `NNNN-short-kebab-title.md` using the next number.
2. Fill in context, decision, alternatives, and consequences. Keep it concise and specific.
3. Open a PR with status `Proposed`. Discussion and approval happen in the PR.
4. On merge, set status `Accepted` and add the ADR to the index.
5. Never rewrite an accepted decision silently. Supersede it with a new ADR and mark the old one
   `Superseded by NNNN`; small clarifications use status `Amended` with a link to the change.

## Status values

- **Proposed** — under discussion in an open PR/issue.
- **Accepted** — implemented or binding for upcoming work.
- **Rejected** — considered and not chosen (kept for context).
- **Superseded by NNNN** — replaced by a newer decision.
- **Deprecated** — no longer applies and has no replacement.
