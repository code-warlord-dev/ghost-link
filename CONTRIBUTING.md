# Contributing to GhostLink

Thanks for considering a contribution. GhostLink is a security-sensitive remote control for a coding
agent, so small, well-tested, well-described changes are valued over large speculative ones.

By participating, you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Security issues must
be reported privately as described in [SECURITY.md](SECURITY.md), not in public issues.

## Before you start

1. Read [Architecture](docs/architecture.md), [Security model](docs/security.md), and the relevant
   parts of the [Roadmap](docs/roadmap.md).
2. Check open issues and the [ADR index](docs/adr/README.md). All planning decisions D1–D4 are
   accepted ([ADR-0002](docs/adr/0002-toolchain-and-dependency-policy.md) to
   [ADR-0005](docs/adr/0005-telegram-long-polling-transport.md)). New decisions are recorded as ADRs;
   changing an accepted decision requires a new superseding ADR.
3. For anything larger than a typo fix, open an issue using the appropriate template and wait for
   triage/decision. Atomic tasks may use the Task template.
4. Never paste tokens, passwords, real Telegram user IDs, private message contents, or production
   logs into an issue or PR. Redact first.

## Security invariants

Every PR must preserve the invariants in [`docs/security.md`](docs/security.md#4-invariants):

- allowlist by numeric `from.id` before any logic; personal chats only;
- separate OS users for the daemon and the agent, with verified isolation;
- no `--auto` for OpenCode; explicit confirmations for privileged actions;
- one active run per session;
- no automatic prompt replay after a failure;
- one-time confirmation buttons with TTL and full visibility of what is approved;
- no secrets in Git, logs, fixtures, or screenshots.

A change that weakens an invariant needs an accepted ADR and explicit maintainer approval. When in
doubt, ask in the issue before writing code.

## Workflow

`main` is protected. All changes — including documentation and agent files — go through a pull
request with green CI and a squash merge.

1. **Create or find an issue.** Describe the problem and scope. Tasks should fit in one PR.
2. **Create a branch from up-to-date `main`.**
3. **Make focused commits** following Conventional Commits.
4. **Open a pull request** using the template, link the issue with `Closes #N`, and fill in testing
   and security sections honestly.
5. **Pass CI.** The required checks are `Repository hygiene`, `Markdown lint`, `Secret scan`,
   `PR title`, and `Rust checks`. Fix failures on the same branch.
6. **Review.** Resolve every review thread. Agent-authored work passes the `review-result` step with
   an explicit verdict before the maintainer merges.
7. **Squash merge** after approval and green checks; the branch is deleted automatically.
8. **Update state.** After a significant step, update `STATE.md`, `NEXT.md`, and `CHANGELOG.md` in
   the same PR (see the `update-state` skill).

### Branch names

Use `<type>/<issue>-<slug>` in lowercase kebab-case. Include the issue number when one exists.

| Type | Example |
| --- | --- |
| `feat` | `feat/42-private-chat-filter` |
| `fix` | `fix/57-duplicate-prompt-on-restart` |
| `docs` | `docs/61-adr-transport` |
| `chore`, `ci` | `ci/64-pin-gitleaks-version` |
| `refactor`, `perf`, `test`, `build`, `style`, `revert` | `refactor/70-split-run-state-machine` |

Dependabot uses its own `dependabot/...` branch names; that is the only exception.

Never push directly to `main`, never force-push `main`, and never disable or bypass CI. Rebasing your
own feature branch and force-pushing it with `--force-with-lease` is fine; update it from `main` when
the ruleset reports it is out of date.

## Commits and PR titles

Commit messages and PR titles follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/):

```text
<type>(<scope>): <summary>
```

- **Types:** `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`,
  `revert`.
- **Scope** is optional and lowercase: `tg`, `opencode`, `core`, `store`, `daemon`, `ci`, `docs`,
  `adr`, `agents`, `security`.
- **Summary** is imperative, has no trailing period, and starts with a non-space character. Aim for
  72 characters; CI enforces a maximum of 100 characters for PR titles.
- **Breaking changes** use `!` after the type/scope (`feat(core)!: drop legacy command`) and a
  `BREAKING CHANGE:` footer in the commit body or PR description.
- Only squash merges are allowed, so **the PR title becomes the commit subject on `main`**. Write it
  as carefully as a commit subject.

Good examples:

```text
feat(tg): add private-chat filter
fix(core): prevent duplicate prompts after restart
docs(adr): record long-polling decision
chore(deps): bump actions/checkout to v7.0.1
```

Bad examples:

```text
Update README                     # no type, not imperative context
feat: Added new stuff.            # past tense and trailing period
fix(Telegram): correct callback   # scope must be lowercase
```

The squash-merged PR body should keep the useful context from the PR description (why, trade-offs,
follow-ups).

### Commit template and local hooks

Enable both once per clone:

```bash
git config commit.template .gitmessage
git config core.hooksPath .githooks
```

The template reminds you of the format. The pre-commit hook blocks staged `.env`/key/database files
and common secret patterns. It can be bypassed with `--no-verify`, but CI secret scanning will still
block a real secret.

## Local checks

Run these before pushing. They are the same checks CI runs.

```bash
# Repository structure, forbidden files, conflict markers, executable bits
./scripts/check-repo.sh

# YAML and JSON syntax (requires Python 3 and PyYAML)
python3 -m pip install pyyaml
python3 scripts/check-config.py

# PR title (use your actual PR title)
./scripts/check-pr-title.sh "feat(tg): add private-chat filter"

# Markdown lint (Node.js/npx or Deno fallback; runs exact CI version 0.25.0)
./scripts/check-markdown.sh

# Secret scan (optional locally; always runs in CI)
gitleaks git --config .gitleaks.toml --redact --verbose .

# Optional Linux-only bubblewrap isolation smoke test (not part of required CI)
./scripts/isolation-check.sh
```

The Markdown wrapper runs `deno run -A npm:markdownlint-cli2@0.25.0` when Deno is available
and falls back to `npx --yes markdownlint-cli2@0.25.0` otherwise.

Rust checks are mandatory as well. The workspace crates live under `crates/`
(`ghost-link-core`, `ghost-link-tg`, `ghost-link-opencode`, `ghost-link-store`, and the
`ghost-linkd` binary):

```bash
# Formatting, lint, tests, and dependency policy (latest stable Rust; CI uses cargo-deny 0.22.3)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo deny check
```

## Toolchain and dependency policy

[ADR-0002](docs/adr/0002-toolchain-and-dependency-policy.md) binds the project to the latest stable
toolchain and fresh dependencies:

- **Rust:** latest stable Rust (currently 1.101.0) and latest stable edition (currently 2024); no MSRV
  pinning and no nightly features in product code or CI. `rust-toolchain.toml` selects the `stable`
  channel with the `clippy` and `rustfmt` components.
- **Workspace:** the Cargo workspace at the repository root has five skeleton crates under
  `crates/`, uses edition 2024, and forbids `unsafe_code` workspace-wide. Commit `Cargo.lock`;
  dependency policy (advisories, bans, licenses, sources) is enforced by `deny.toml`.
- **Dependencies:** use the newest compatible releases when adding a dependency, commit `Cargo.lock`,
  and keep dependencies fresh with weekly grouped Dependabot updates.
- **Tools:** latest stable or LTS releases only, never alpha or nightly. GitHub Actions stay pinned by
  full commit SHA and are updated by Dependabot.
- **Compatibility exceptions:** only when an upstream dependency or tool genuinely does not support
  the latest toolchain. Document the failing version and evidence in the PR, keep the exception
  narrow, and open a follow-up issue to remove the pin. Never downgrade silently.
- **Security fixes take priority over freshness.**

## Definition of Done

A PR is ready to merge when:

- [ ] The linked issue's acceptance criteria are met; unrelated changes are split out.
- [ ] Behavior changes have tests; bug fixes have a regression test where practical.
- [ ] Formatting, linting (`clippy -D warnings`), Rust tests, `cargo deny check`, and repository
      checks pass locally and in CI.
- [ ] No secrets, real user IDs, private message contents, or runtime database files are included.
- [ ] Security invariants are preserved or an accepted ADR covers the change.
- [ ] Public documentation is updated in English; ADRs are added or updated for decisions.
- [ ] `STATE.md`, `NEXT.md`, and `CHANGELOG.md` are updated for significant steps.
- [ ] All review threads are resolved and the PR title follows Conventional Commits.

## Agent and AI-assisted contributions

Agent workflows are defined in [`AGENTS.md`](AGENTS.md) and [`.agents/skills/`](.agents/README.md).
The orchestrator plans, delegates in background subagents, reviews with `review-result`, and never
edits files directly. The same branch, CI, review, and Definition of Done rules apply to human and
agent authors. A human maintainer remains responsible for what is merged.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
