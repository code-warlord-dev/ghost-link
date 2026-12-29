# Changelog

All notable changes to GhostLink are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Initial repository bootstrap for GhostLink: MIT license, logo, badges, English public
  documentation (architecture, roadmap, security model, secrets handling, repository settings,
  contributing, security policy, code of conduct, support), and ADR scaffold with ADR-0001 for the
  repository workflow.
- GitHub collaboration setup: protected `main` and `v*` tag rulesets, pull request and issue
  templates, CODEOWNERS, Conventional Commit message template, repository labels, Dependabot for
  GitHub Actions, generated release-note categories, and repository security features (secret
  scanning, push protection, private vulnerability reporting, Dependabot alerts and security updates).
- CI baseline: repository hygiene, YAML/JSON syntax validation, Markdown lint, pinned gitleaks
  history scan, and Conventional Commit PR title validation.
- Local secret protection: `.gitignore`, `.env.example`, `.gitleaks.toml`, and a tracked pre-commit
  hook for staged secret patterns and forbidden files.
- Agent workspace: `AGENTS.md` orchestrator rules, seven skills under `.agents/skills/`, and
  `STATE.md` / `NEXT.md` state files.

### Changed

- Adopted ADR-0002: D4 selects Rust with the latest stable toolchain (currently 1.101.0) and edition
  (currently 2024), plus a freshness policy for the latest compatible dependencies and tools with
  explicit documented compatibility exceptions.
- Added `rust-toolchain.toml` selecting the `stable` channel with the `clippy` and `rustfmt`
  components and the `minimal` profile.
- Updated CI Markdown lint to Node.js 26 LTS.
