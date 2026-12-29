<!--
PR titles are validated in CI and must follow Conventional Commits:
  <type>(<scope>): <summary>
Example: fix(core): prevent duplicate prompts after restart

Keep public repository content in English. Do not include secrets, tokens,
private message contents, or real user identifiers.
-->

## Summary

<!-- What changed and why. Link the design or ADR if relevant. -->

## Related issue

<!-- Use a closing keyword so the issue closes on merge. -->
Closes #

## Type of change

- [ ] `feat` — user-visible feature
- [ ] `fix` — bug fix
- [ ] `docs` — documentation only
- [ ] `refactor`, `perf`, or `style` — internal change
- [ ] `test`, `build`, `ci`, or `chore` — tooling or maintenance
- [ ] Breaking change (`!` in title and `BREAKING CHANGE:` in description)

## How was it tested?

<!-- Commands, test names, manual scenarios. Write "not run" and explain if N/A. -->

## Security and invariants

- [ ] No secrets, tokens, real user IDs, or private message contents are included.
- [ ] Runtime or agent-control changes respect the invariants in
      [`docs/security.md`](../docs/security.md): allowlist by numeric `from.id`,
      OS isolation, no `--auto`, one active run per session, no automatic prompt
      replay, and one-time confirmation buttons with TTL.
- [ ] Not applicable to this change.

## Checklist

- [ ] The PR title follows Conventional Commits (see [`CONTRIBUTING.md`](../CONTRIBUTING.md)).
- [ ] The change is focused; unrelated edits are split into separate PRs.
- [ ] Tests cover new behavior or the fix where applicable.
- [ ] Public documentation is updated in English (and ADRs when a decision changed).
- [ ] `STATE.md`, `NEXT.md`, and `CHANGELOG.md` are updated for significant steps.
- [ ] `./scripts/check-repo.sh`, `python3 scripts/check-config.py`, and Markdown lint pass locally.
- [ ] CI is green.
