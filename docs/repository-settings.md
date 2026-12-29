# Repository settings

This document records the GitHub configuration for `code-warlord-dev/ghost-link`. Machine-readable
ruleset payloads live in [`.github/rulesets/`](../.github/rulesets/).

## General

| Setting | Value |
| --- | --- |
| Visibility | Public |
| Default branch | `main` |
| License | MIT |
| Issues | Enabled (templates in `.github/ISSUE_TEMPLATE/`, blank issues disabled) |
| Wiki / Projects / Discussions | Disabled; documentation lives in `docs/` and decisions in issues/PRs |
| Merge methods | Squash only (`allow_squash_merge=true`, merge commits and rebase disabled) |
| Branch cleanup | Delete head branches automatically after merge |
| Auto-merge / update branch | Enabled; still requires all checks and the ruleset |
| Topics | `telegram`, `telegram-bot`, `opencode`, `ai-agent`, `coding-agent`, `rust`, `sqlite`, `remote-control`, `long-polling`, `systemd` |
| Social preview | `assets/social-preview.jpg` (manual upload; not configured yet) |

Only squash merges are allowed, so the **pull request title becomes the commit subject** on `main`.
The `PR title` check enforces Conventional Commits.

## Social preview

GitHub's social preview image cannot be configured through an API. The prepared asset is
[`assets/social-preview.jpg`](../assets/social-preview.jpg), a 1280×640 optimized JPEG sized for
GitHub's social preview. It is **not yet uploaded**; upload it manually via GitHub repository
**Settings → Social preview → Edit → Upload an image**.

## Rulesets

Both rulesets are active and have **no bypass actors** — repository administrators are subject to them
too. They can only be changed through GitHub's ruleset management, not bypassed by pushing.

### `Protect main` (branch ruleset)

Source: [`main.json`](../.github/rulesets/main.json). Targets `refs/heads/main`.

- Block branch deletion.
- Block force pushes (non-fast-forward updates).
- Require linear history.
- Require a pull request before merging:
  - required approving reviews: **0** — the repository has a single maintainer account, and GitHub
    does not allow self-approval. Reviews are still expected by process: external and Dependabot PRs
    are reviewed by the maintainer, and the agent orchestrator runs `review-result` before merging;
  - dismiss stale reviews on push (kept for future collaborators);
  - review thread resolution required;
  - allowed merge method: **squash** only.
- Require status checks, **strictly up to date** with `main`:

| Required check | Workflow job | Covers |
| --- | --- | --- |
| `Repository hygiene` | `hygiene` | Required files, forbidden tracked files, conflict markers, executable bits, YAML/JSON syntax. |
| `Markdown lint` | `markdown` | `markdownlint-cli2` across tracked Markdown (raw Russian planning notes excluded). |
| `Secret scan` | `secrets` | Full-history gitleaks scan with pinned binary and checksum. |
| `PR title` | `pr-title` | Conventional Commit validation of the pull request title. |
| `Rust checks` | `rust` | Workspace `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --all-features --locked`, and `cargo deny check` (cargo-deny 0.22.3) on the latest stable Rust. |

The required contexts use GitHub Actions integration ID `15368`. If a job is renamed, update
`.github/rulesets/main.json` and the live ruleset in the same PR.

### `Protect release tags` (tag ruleset)

Source: [`release-tags.json`](../.github/rulesets/release-tags.json). Targets `refs/tags/v*`.

- Block tag deletion.
- Block force updates (non-fast-forward / tag move).

Releases are created from signed or maintainer-pushed `v*` tags only after Phase 6. Tag creation is
not restricted to a workflow yet.

### Bootstrap note

The initial bootstrap commit was pushed to `main` before the ruleset existed, because protection
requires the branch to exist. This is the only direct push to `main`. Every later change — including
changes to this document and the rulesets — goes through a pull request.

## Security features

- Secret scanning and push protection: enabled.
- Private vulnerability reporting: enabled (`SECURITY.md`).
- Dependabot alerts and Dependabot security updates: enabled.
- Dependabot version updates: `.github/dependabot.yml` (weekly grouped updates for GitHub Actions
  and Cargo, both Monday 06:00 UTC with up to 5 open PRs; Cargo uses the committed `Cargo.lock`).
- Actions workflow token: read-only by default, cannot approve pull request reviews.
- CI permissions are declared explicitly; workflows do not use `pull_request_target`.
- Actions are pinned to full commit SHAs and updated by Dependabot.

## Labels

| Label | Purpose |
| --- | --- |
| `bug` | Reproducible defect. |
| `enhancement` | Proposed feature or improvement. |
| `task` | Atomic implementation/maintenance task for a PR. |
| `security` | Security-relevant hardening, docs, or review. |
| `documentation` | Docs-only or docs-heavy change. |
| `ci` | Workflows, rulesets, release tooling. |
| `dependencies` | Dependency updates (Dependabot). |
| `triage` | New issue awaiting triage. |
| `skip-changelog` | Exclude a PR from generated release notes. |
| `breaking-change` | Incompatible change; requires `!` and a `BREAKING CHANGE:` footer per ADR or release note. |

GitHub default labels (`good first issue`, `help wanted`, `question`, `wontfix`, `duplicate`,
`invalid`) remain available.

## Verification

### Bootstrap verification (2026-12-29)

- Initial CI run [52500453663](https://github.com/code-warlord-dev/ghost-link/actions/runs/52500453663) on the bootstrap push to `main` completed with `success` (`Repository hygiene`, `Markdown lint`, `Secret scan`; `PR title` skipped on push).
- Rulesets were applied from the committed payloads with no bypass actors: `Protect main` (ID `30784027`, branch) and `Protect release tags` (ID `30784029`, tag).
- Phase 1.1 (2026-12-29): required context `Rust checks` added to the live `Protect main` ruleset (ID `30784027`); five contexts enforced (strict, no bypass).
- The documentation verification PR passed all required checks in effect at the time (`Repository hygiene`, `Markdown lint`, `Secret scan`, `PR title`) and was squash-merged into `main` with the branch deleted.

```bash
# List rulesets and inspect the main branch rules
gh ruleset list --repo code-warlord-dev/ghost-link
gh api repos/code-warlord-dev/ghost-link/rules/branches/main

# Inspect repository settings
gh repo view code-warlord-dev/ghost-link --json mergeCommitAllowed,rebaseMergeAllowed,squashMergeAllowed,deleteBranchOnMerge,hasIssuesEnabled,hasWikiEnabled,hasDiscussionsEnabled

# Inspect security settings
gh api repos/code-warlord-dev/ghost-link --jq '.security_and_analysis'
gh api repos/code-warlord-dev/ghost-link/private-vulnerability-reporting
```

## Changing a ruleset

1. Open an issue and PR that updates the JSON payload and this document.
2. After merge, apply the payload with an admin token:

   ```bash
   # Create (first time)
   gh api --method POST repos/code-warlord-dev/ghost-link/rulesets \
     --input .github/rulesets/main.json

   # Update (replace <RULESET_ID> with the ID from `gh api repos/code-warlord-dev/ghost-link/rulesets`)
   gh api --method PUT repos/code-warlord-dev/ghost-link/rulesets/<RULESET_ID> \
     --input .github/rulesets/main.json
   ```

3. Verify with `gh api repos/code-warlord-dev/ghost-link/rules/branches/main` and add a screenshot or
   command output to the PR if protection changed.
