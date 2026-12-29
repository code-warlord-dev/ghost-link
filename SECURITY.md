# Security Policy

GhostLink controls a local coding agent that can edit files and run shell commands. Security reports
are taken seriously and handled privately.

## Supported versions

| Version | Supported |
| --- | --- |
| `main` (pre-alpha) | Best-effort fixes; no stable release exists yet. |
| Tagged releases | None at bootstrap. Support policy will be defined before the first release. |

## Reporting a vulnerability

**Do not open a public issue, discussion, or pull request for a vulnerability.**

Use GitHub's private vulnerability reporting:
[**Report a vulnerability privately**](https://github.com/code-warlord-dev/ghost-link/security/advisories/new).

Please include:

- a short summary and the affected component or invariant;
- the commit, branch, or version you tested;
- prerequisites and minimal reproduction steps on a **test** bot and repository;
- security impact: what an attacker gains and which boundary is crossed;
- any suggested fix or mitigation you are comfortable sharing.

Guidelines:

- Never include real tokens, passwords, private keys, or private message contents. If a secret has
  leaked, rotate it first; do not send the live value.
- Test only against your own instance or a disposable test environment. Do not access other people's
  data, run destructive tests against systems you do not own, or use social engineering.
- Give the maintainer a reasonable opportunity to fix the issue before public disclosure. We will
  coordinate a disclosure date with you.

## What to expect

- Best-effort acknowledgement within **3 business days**.
- An initial assessment and next steps, then updates as the fix progresses.
- Credit in the advisory or changelog if you wish (or anonymity on request).
- No bug bounty or monetary reward is offered. This is a personal open-source project.

## Scope

**In scope:**

- bypassing the `from.id` allowlist, personal-chat restriction, or callback authorization;
- reusing, skipping TTL on, or double-spending confirmation buttons;
- executing a privileged action without a complete, explicit confirmation;
- breaking daemon/agent OS-user isolation or reading bot/daemon secrets as the agent user;
- automatic prompt replay, duplicate run, or duplicate action after crash, timeout, or reconnect;
- leaking secrets or message contents through logs, errors, outbound messages, fixtures, or CI;
- supply-chain or workflow issues in this repository (for example an unsafe workflow that exposes
  tokens);
- denial of service that breaks the safety invariants above.

**Out of scope:**

- vulnerabilities in Telegram, OpenCode, Cloudflare, the operating system, or the model provider —
  report those upstream;
- attacks requiring root/physical access to the laptop or an already-compromised owner session,
  unless they bypass the documented deny/confirmation limits;
- model mistakes that do not cross an OS, permission, allowlist, or confirmation boundary;
- missing best-practice headers on GitHub-rendered pages.

## Security model and invariants

The threat model, invariants, OpenCode permission baseline, and deployment checklist are documented
in [`docs/security.md`](docs/security.md). Secret storage, rotation, and leak response are documented
in [`docs/secrets.md`](docs/secrets.md).

## Safe harbor

Good-faith research that follows this policy and avoids privacy violations, data destruction, and
service disruption will not result in legal action or a ban from the project. If you are unsure about
a test, ask privately first.
