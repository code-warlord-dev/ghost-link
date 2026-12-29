# Architecture Decision Records

An Architecture Decision Record (ADR) captures a decision that is expensive to reverse or that shapes
the system's boundaries: architecture, security invariants, persistence, transport, external
dependencies, or the development process. ADRs describe **why**, not how to use a feature.

## Index

| ADR | Title | Status | Date |
| --- | --- | --- | --- |
| [0001](0001-repository-workflow.md) | Repository workflow and protected `main` | Accepted | 2026-12-29 |
| [0002](0002-toolchain-and-dependency-policy.md) | Toolchain and dependency freshness policy (D4: Rust) | Accepted | 2026-12-29 |

## Open decisions from planning

The development plan tracks four decisions. D4 is accepted and recorded as
[ADR-0002](0002-toolchain-and-dependency-policy.md). The three decisions below are **not yet
accepted** and therefore have no ADR number yet. Each becomes the next numbered record (`0003`
onward) once decided:

| ID | Question | Recommendation in the plan | Status |
| --- | --- | --- | --- |
| D1 | Adopt/fork an existing Telegram bot or build from scratch? | Evaluate existing bots first on a test repository. | Open |
| D2 | Agent backend: direct OpenCode server API or Open WebUI? | OpenCode server API directly. | Open |
| D3 | Transport: long polling or a Cloudflare Worker webhook relay? | Long polling, outbound only. | Open |
| D4 | Implementation language: Rust, TypeScript, or C#? | Rust. | Accepted — [ADR-0002](0002-toolchain-and-dependency-policy.md) (Rust, latest stable, edition 2024) |

Do not implement code that depends on an open decision until the corresponding ADR is accepted.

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
