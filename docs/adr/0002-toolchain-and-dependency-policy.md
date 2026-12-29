# ADR-0002: Toolchain and dependency freshness policy (D4: Rust)

- **Status:** Accepted
- **Date:** 2026-12-29
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#3](https://github.com/code-warlord-dev/ghost-link/issues/3), [ADR-0001](0001-repository-workflow.md), [Roadmap](../roadmap.md)

## Context

The project owner requires GhostLink to use the newest stable Rust and all stable features it
offers, and the latest versions of every tool and dependency, except in rare cases of genuine
dependency incompatibility. This policy decides D4 (implementation language) and sets how the
project tracks its toolchain, dependencies, and CI tooling over time.

The development plan recommended Rust for D4. GhostLink is a pre-alpha local daemon with no users
or compatibility commitments yet, so carrying an old minimum supported Rust version (MSRV) or
freezing tools at project start would only accumulate upgrade debt. Facts verified on 2026-12-29:

- Latest stable Rust is **1.101.0**, released 2026-12-24; the latest stable edition is **2024**.
  Rust 1.101.0 does not accept a newer edition value.
- Latest Node.js LTS is **26.15.1 "Lithium"** (2026-12-17); the Node.js 27 line is still alpha.
- Latest OpenCode release is **v2.7.0** (2026-12-29).
- Current pinned or configured tools are already at their latest stable releases:
  `markdownlint-cli2` 0.25.0, `gitleaks` 8.30.1, `actionlint` 1.7.12, `actions/checkout` v7.0.1,
  and `actions/setup-node` v7.2.0.

Without an explicit policy, contributors and agents could silently pin old toolchains or leave
dependencies stale, and compatibility exceptions would be hard to audit.

## Decision

1. **D4 accepted: implementation language is Rust.** The daemon is written in Rust with `core` free
   of I/O, and the Cargo workspace lands in Phase 1.1.
2. **Track the latest stable Rust and edition.** The baseline is Rust **1.101.0** with edition
   **2024**. Adopt a newer stable edition when it reaches stable. There is no MSRV pinning. Do not
   use nightly features in product code or CI. `rust-toolchain.toml` selects channel `stable` with
   the `clippy` and `rustfmt` components and the `minimal` profile, so contributors and CI use the
   newest stable toolchain.
3. **Latest compatible dependencies.** Choose the newest compatible releases when adding a
   dependency and commit `Cargo.lock`. Keep dependencies fresh: enable weekly grouped Cargo
   Dependabot updates once the workspace exists. When the Rust workspace lands, CI must run `fmt`,
   `clippy -D warnings`, `test`, and `cargo deny` or `cargo audit`. Do not blindly pin old APIs.
4. **Latest stable or LTS tooling.** Tooling uses latest stable or LTS releases, never alpha or
   nightly builds. Current baselines: Node.js **26.x LTS** (currently 26.15.1) for Markdown lint in
   CI, `actions/checkout` v7.0.1, `actions/setup-node` v7.2.0, `markdownlint-cli2` 0.25.0,
   `gitleaks` 8.30.1, and `actionlint` 1.7.12. GitHub Actions remain pinned by full commit SHA and
   are updated by Dependabot. The Phase 0.2 OpenCode API spike targets **v2.7.0** (latest release as
   of 2026-12-29).
5. **Explicit compatibility exceptions.** Pin an older dependency or tool only when an upstream
   dependency or tool genuinely does not support the latest Rust toolchain or tool version, or when
   a transitive conflict has no current resolution. Document the exception in the PR with the
   failing version and evidence, limit its scope, and open a follow-up issue to remove the pin.
   Never downgrade silently. Security fixes always take priority over freshness.

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Pin an old MSRV and old tool versions | Misses compiler fixes, diagnostics, performance, and stable language features; creates upgrade debt and has no external compatibility obligations in pre-alpha. |
| Use nightly Rust and unstable features | Builds become less reproducible and can break without notice; the owner asked for the newest stable Rust, not nightly. |
| Latest versions at project start, then freeze forever | Dependencies and tooling rot quickly, security patches are missed, and ecosystem updates get harder over time. |

## Consequences

### Positive

- New stable Rust features, tooling improvements, and security fixes are available immediately.
- No MSRV upgrade debt and no stale dependency backlog while the project is pre-alpha.
- Reproducible builds rely on `Cargo.lock` and full-SHA action pins while the `stable` toolchain
  channel floats to the latest stable release.

### Negative

- Higher churn: new Rust releases, editions, and dependency updates require prompt attention.
- Occasional breakage from upstream changes; CI must be kept green with quick updates and breaking
  dependency changes fixed promptly.
- Builds fetch the current `stable` toolchain and latest compatible dependency updates, so local
  toolchains can differ in patch or minor versions between contributors unless updated.

### Follow-up

- Add the Cargo workspace and Rust CI (`fmt`, `clippy -D warnings`, `test`, `cargo deny` or
  `cargo audit`) on the latest stable Rust and edition 2024 in Phase 1.1.
- Enable weekly grouped Cargo Dependabot updates once `Cargo.lock` exists.
- Run the Phase 0.2 API spike against OpenCode v2.7.0 or newer; the local CLI is 2.6.7 and must be
  upgraded before the spike.
- Record every compatibility exception with its PR evidence and a follow-up issue to remove the
  pin.

## References

- [Rust stable channel manifest](https://static.rust-lang.org/dist/channel-rust-stable.toml)
- [Node.js release index](https://nodejs.org/dist/index.json)
- [OpenCode v2.7.0](https://github.com/anomalyco/opencode/releases/tag/v2.7.0)
- [gitleaks v8.30.1](https://github.com/gitleaks/gitleaks/releases/tag/v8.30.1)
- [actionlint v1.7.12](https://github.com/rhysd/actionlint/releases/tag/v1.7.12)
- [markdownlint-cli2](https://www.npmjs.com/package/markdownlint-cli2)
- [Development plan](<../Telegram-пульт для локального AI-агента план разработки.md>)
- [ADR-0001: Repository workflow and protected main](0001-repository-workflow.md)
