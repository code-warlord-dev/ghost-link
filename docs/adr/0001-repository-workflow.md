# ADR-0001: Repository workflow and protected `main`

- **Status:** Accepted
- **Date:** 2026-12-29
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [Repository settings](../repository-settings.md), [`.github/rulesets/`](../../.github/rulesets/)

## Context

GhostLink starts as a public, single-maintainer project that will be developed with an AI agent
orchestrator. The development plan requires all work to happen in short-lived branches, go through
CI, and be merged into `main` only after review. At the same time, the repository must not block the
solo maintainer behind an approval that GitHub does not allow them to give to themselves.

The workflow also has to protect the repository itself: secrets must not land in history, the default
branch must not be rewritten, and release tags must be immutable.

## Decision

1. **Repository identity.** Public repository `code-warlord-dev/ghost-link`, default branch `main`,
   MIT license. Public documents are written in English. Agent working documents (`AGENTS.md`,
   `STATE.md`, `NEXT.md`, `.agents/`) are written in Russian, the working language of the maintainer
   and orchestrator.
2. **Branch model.** One long-lived branch, `main`. All later changes happen on short-lived branches
   created from `main` and named `<type>/<issue>-<slug>` (for example `feat/42-private-chat-filter`),
   where `<type>` matches the Conventional Commit type. Documentation and chores follow the same
   flow. The only direct push to `main` was the bootstrap commit, made before protection could be
   enabled.
3. **Protected `main`.** An active ruleset with **no bypass actors** enforces:
   - no deletion, no force pushes, linear history;
   - pull request required; merge only by **squash**;
   - review conversation resolution required; **zero required approvals**, because there is one
     maintainer account and GitHub forbids self-approval. Review is still mandatory by process:
     external and Dependabot PRs are reviewed by the maintainer, and agent work passes
     `review-result` before a merge is proposed;
   - strict required status checks: `Repository hygiene`, `Markdown lint`, `Secret scan`, `PR title`.
4. **Immutable release tags.** A second active ruleset with no bypass actors blocks deletion and
   force updates of `v*` tags. Tag creation is allowed until a release workflow exists.
5. **Conventional Commits.** Commits and PR titles follow `<type>(<scope>): <summary>`. Because only
   squash merges are allowed, CI validates the PR title and the squash commit subject is the PR
   title. A local `.gitmessage` template and `.githooks/pre-commit` safety net are provided.
6. **CI and security baseline.** CI runs with `contents: read`, pins third-party actions by full
   commit SHA, validates repository hygiene/configuration/Markdown, runs a pinned gitleaks history
   scan, and uses no repository secrets. Secret scanning, push protection, private vulnerability
   reporting, and Dependabot alerts/security updates are enabled on GitHub.
7. **Agent workflow.** The orchestrator never edits code directly, delegates work in background
   subagents, opens an issue and PR for every change, and keeps `STATE.md`, `NEXT.md`,
   `CHANGELOG.md`, and `docs/adr/` current. These rules live in [`AGENTS.md`](../../AGENTS.md).

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Allow direct pushes to `main` for a solo maintainer | Removes the audit trail and lets mistakes bypass CI and secret scanning. |
| Require one approving review | Impossible to satisfy on a solo account without self-approval; would force an admin bypass or a second account. Review stays a process requirement with `CODEOWNERS` auto-request. |
| Long-lived `develop` branch (Git Flow) | Extra integration branch and merge overhead with no benefit for a continuously delivered local daemon. |
| Ruleset bypass for repository administrators | A safety net that admins routinely bypass is not a safety net; the maintainer can still edit the ruleset deliberately in an emergency. |
| Merge commits and rebase merges | Noisy history; squash produces one conventional, revert-friendly commit per PR. |
| Validate commit messages only | Squash merge discards branch commit subjects; the PR title is what actually lands on `main`. |

## Consequences

### Positive

- Every change on `main` has an issue/PR trail and passed the same four checks.
- Force pushes, branch deletion, and tag rewriting are blocked even for the maintainer.
- External contributors and Dependabot cannot merge without the maintainer acting.
- The repository starts with no long-lived secrets and a tested secret-scanning path.

### Negative

- Updating a PR branch is required when `main` moves (`strict_required_status_checks_policy`).
- Renaming a CI job requires updating both the workflow and the ruleset JSON/live ruleset in one
  change, otherwise merges block.
- If CI itself is broken on `main`, the maintainer must edit the ruleset via GitHub administration
  for an emergency fix and restore it afterwards. This is intentionally not a one-click bypass.
- Zero required approvals rely on maintainer discipline; branch protection enforces CI, not judgment.

### Follow-up

- Enable Cargo Dependabot and Rust checks (`fmt`, `clippy -D warnings`, `test`, `cargo deny`) in Phase 1.1
  and add their job names to the required checks.
- Revisit required approvals if a second maintainer joins.
- Configure tag creation restriction and release automation in Phase 6.
