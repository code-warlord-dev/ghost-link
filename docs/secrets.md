# Secrets and credentials

GhostLink is a remote control for a coding agent, so a leaked credential is not a cosmetic problem:
the Telegram bot token and the OpenCode password together grant control over code and shell access.
This document defines how secrets are handled in development, CI, and production.

## Golden rules

1. **Never commit a real secret** — not in code, config, docs, tests, fixtures, screenshots, commit
   messages, issue/PR bodies, or logs. Use placeholders from [`.env.example`](../.env.example).
2. **The repository contains zero production secrets.** GitHub Actions secrets are not required for
   the current CI workflows; the only token used is the short-lived automatic `GITHUB_TOKEN`.
3. **Production secrets live outside the repository and are never world-readable.** The Telegram
   bot token and OpenCode server password live in root-managed files delivered by systemd
   `LoadCredential=`. The OpenCode Go provider OAuth credential lives in the agent-owned OpenCode
   data store (`0600`) because the `agent` OpenCode process must read it. Never put either kind in
   a world-readable `.env`, in the repository checkout, or in public docs/logs.
4. **The agent OS user cannot read the bot token or the OpenCode server password.** The OpenCode
   Go provider OAuth credential is necessarily readable by the `agent` OpenCode process/state
   (`0600` agent-owned); other OS users cannot read it. Isolation is verified on the real host.
5. **If a real secret ever reached Git history, a log, or a public issue, rotate it first.** Removing
   the text is not enough.

## Secret inventory

| Secret | Source | Used by | Production storage | Notes |
| --- | --- | --- | --- | --- |
| Telegram bot token | @BotFather | `ghost-linkd` | systemd credential `telegram_bot_token` | Restrict the bot from being added to groups in @BotFather. Revoke with `/revoke`. |
| OpenCode server password | Generated locally (high-entropy random) | `ghost-linkd` → `opencode serve` | systemd credential `opencode_password`; password hash/config for OpenCode | Server binds `127.0.0.1` only; unique per machine. |
| OpenCode Go provider OAuth credential | Owner's active OpenCode profile (`opencode auth export`, re-import when the subscription/token changes) | `opencode serve` (as `agent`) | Agent-owned `/var/lib/opencode/data/opencode/opencode.db` (`0600`, under `/var/lib/opencode` `0700`) | Imported with `opencode auth import --standalone`; necessarily readable by the `agent` OpenCode process, not by other OS users; never printed or committed. |
| Heartbeat shared secret (Phase 5, optional) | Random 32+ bytes | `ghost-linkd` and Cloudflare Worker | systemd credential `heartbeat_secret`; Worker secret binding | Only authenticates heartbeat writes; never on the message path. |
| Release/signing credentials (future) | GitHub/environment-specific | Release workflow | GitHub Environment secret with required reviewers, if releases need one | Not set at bootstrap. Prefer short-lived OIDC tokens over long-lived PATs. |

Non-secret runtime settings live in the TOML configuration described in
[Configuration](configuration.md) and [`config/ghost-link.example.toml`](../config/ghost-link.example.toml).
Credential loading is implemented: the daemon reads `$CREDENTIALS_DIRECTORY/telegram_bot_token`
and `$CREDENTIALS_DIRECTORY/opencode_password` when `CREDENTIALS_DIRECTORY` is set, falling back to
`TELEGRAM_BOT_TOKEN` and `OPENCODE_PASSWORD` for local development. The variable names in
`.env.example` document those local fallbacks, and the handling rules above do not depend on them.

## Local development

```bash
cp .env.example .env
chmod 600 .env
# Edit .env and insert local test credentials only.
```

- `.env`, `.env.*` (except `.env.example`), `.direnv/`, `.envrc`, `secrets/`, and common key formats
  are git-ignored and blocked by the pre-commit hook.
- Use a **separate test bot** or a revoked token for development. Never point a development instance
  at real projects while using a token you also use in production.
- Do not prefix secrets with `VITE_`, `NEXT_PUBLIC_`, or similar public variables.

### Local pre-commit protection

Enable the tracked hook once per clone:

```bash
git config core.hooksPath .githooks
```

The hook blocks staged `.env` files, key/keystore/database files, and common secret patterns
(Telegram bot tokens, GitHub tokens, private key blocks, AWS keys). It is a fast safety net and can be
bypassed with `--no-verify`; CI runs a full [gitleaks](../.gitleaks.toml) history scan on every push
and pull request, and GitHub secret scanning with push protection is enabled on the repository.

Run gitleaks locally if installed:

```bash
gitleaks git --config .gitleaks.toml --redact --verbose .
```

## Production delivery with systemd

Store credential files outside the repository in root-only credential directories, separate from the
non-secret configuration:

```text
/etc/ghostlink/                           root:ghostlink  0750
├── ghost-link.toml                       root:ghostlink  0640
└── credentials/                          root:root       0700
    ├── telegram_bot_token                root:root       0600
    └── opencode_password                 root:root       0600

/etc/opencode/                            root:root       0755
├── opencode.json                         root:root       0644
└── credentials/                          root:root       0700
    └── opencode_password                 root:root       0600

/var/lib/opencode/                        agent:agent     0700
└── data/opencode/opencode.db             agent:agent     0600
    # OpenCode Go provider OAuth credential (agent-owned; readable by `agent` only)
```

Reference the daemon credentials from the `ghost-linkd` service unit template
([`deploy/systemd/ghost-linkd.service`](../deploy/systemd/ghost-linkd.service)):

```ini
[Service]
User=ghostlink
Group=ghostlink
LoadCredential=telegram_bot_token:/etc/ghostlink/credentials/telegram_bot_token
LoadCredential=opencode_password:/etc/ghostlink/credentials/opencode_password
```

systemd reads these files as root and exposes read-only copies to the service under
`$CREDENTIALS_DIRECTORY`, readable only by the service user. The daemon runtime reads
`$CREDENTIALS_DIRECTORY/telegram_bot_token` and `$CREDENTIALS_DIRECTORY/opencode_password` (falling
back to `TELEGRAM_BOT_TOKEN` and `OPENCODE_PASSWORD` only for local development). The daemon does
not read the root-only credential files directly and never logs the values. The unit template keeps
both `LoadCredential=` lines while the files must already exist before systemd starts the unit.

The OpenCode service runs as a **different** OS user and must not be able to read `/etc/ghostlink`,
the daemon's credential directory, or the daemon's environment. The
[`deploy/systemd/opencode.service`](../deploy/systemd/opencode.service) template wires its own
credential source `/etc/opencode/credentials/opencode_password` into `OPENCODE_PASSWORD` through
`LoadCredential=` and hides `/etc/ghostlink` and `/var/lib/ghostlink`; the password value must match
the daemon's `opencode_password` credential and both copies must be rotated together. The production
layout and provisioning commands are documented in [Isolation](isolation.md).

### OpenCode Go provider credential (agent-owned)

The built-in OpenCode Go provider (`opencode-go/deepseek-v4.1-flash`) uses an OAuth credential
stored by OpenCode, not in `/etc/opencode/opencode.json` and not in a `LoadCredential=` file. On
the target host it was imported into the isolated `agent` OpenCode data store with:

1. export the owner's active credential locally from the owner's OpenCode profile
   (`opencode auth export`) without printing it;
2. stage it briefly in a root-only temporary file outside the repository (mode `0600`);
3. import it as the `agent` service user with `opencode auth import --standalone`. The
   `--standalone` flag is required: without it the CLI tries to bind port `49374`, which belongs
   to the unrelated pre-existing OpenCode instance and must be left untouched;
4. verify with `opencode auth list --standalone` as `agent` (it reports `OpenCode Default
   stored`);
5. delete the root-only temporary export immediately; no secret value is logged, printed, or
   committed.

The resulting credential database `/var/lib/opencode/data/opencode/opencode.db` is `0600` owned by
`agent:agent` under `/var/lib/opencode` (`0700`). This is an explicit security nuance compared with
root-only `LoadCredential=` secrets: the provider OAuth token is necessarily readable by the
`agent` OpenCode process and its state, while other OS users (including `ghostlink`) cannot read
it. The Telegram bot token and OpenCode server password remain root-only and unreadable by
`agent`.

When the owner's OpenCode subscription or token changes, repeat the same export → temporary
root-only staging → `opencode auth import --standalone` as `agent` → verify → delete temporary
export flow. Re-importing does not change the permission baseline in `/etc/opencode/opencode.json`.
See [the production configuration report](isolation/2026-12-31-production-configuration.md).

Non-secret configuration (allowlist, project list, backend URL, timeouts) lives in the TOML file
documented in [Configuration](configuration.md) and
[`config/ghost-link.example.toml`](../config/ghost-link.example.toml). It must not contain
credentials. The configuration loader never reads credentials; the daemon runtime loads the Telegram
token and OpenCode password from the systemd credential directory or the local-development
`TELEGRAM_BOT_TOKEN` / `OPENCODE_PASSWORD` fallbacks.

## GitHub repository settings

- **Secret scanning** and **push protection** are enabled; GitHub blocks supported secrets before they
  are pushed and alerts on others.
- **Private vulnerability reporting** is enabled so leaks can be reported without a public issue.
- **Dependabot alerts** and **Dependabot security updates** are enabled.
- **Actions workflow token** defaults to read-only (`contents: read`) and cannot approve pull
  requests. Each workflow keeps explicit least-privilege `permissions`.
- **Third-party actions are pinned to full commit SHAs** and updated by Dependabot. New actions need a
  review before use.
- Never use `pull_request_target` with untrusted code checkout. Do not print secrets in workflow logs,
  even masked ones.

No repository secrets need to be configured for the bootstrap CI. If a future workflow needs one:

1. Prefer an environment-scoped secret with required reviewers.
2. Document its name and purpose in this file (never its value).
3. Grant the workflow the minimum permissions and never expose it to fork PRs.
4. Rotate it when no longer used.

## Logging and error handling

- Log identifiers and statuses only: `chat_id`, `update_id`, `run_id`, `session_id`, adapter state.
- Never log message text, prompts, tool output, complete update payloads, authorization headers,
  cookies, or credential file contents.
- Error messages from HTTP clients must not include headers or full request bodies.
- Outbound error reports to Telegram must be generic; details stay in local logs with secrets redacted.
- Use `ghost_link_core::Redacted<T>` for secret values: its `Debug` and `Display` always render
  `[REDACTED]`, and the inner value requires an explicit `expose_secret()`. Avoid deriving `Debug`
  on structs that hold secrets.

## Rotation

| Credential | Rotation procedure |
| --- | --- |
| Telegram bot token | Revoke in @BotFather (`/revoke`) → write new token to root-only file → restart `ghost-linkd` → verify old token is rejected. |
| OpenCode password | Generate a new random password → update OpenCode config and credential file → restart OpenCode and `ghost-linkd` → verify old password fails. |
| OpenCode Go provider OAuth credential | In the owner's OpenCode profile run `opencode auth export` → stage the value briefly in a root-only `0600` temp file (never print or commit) → as `agent` run `opencode auth import --standalone` (without `--standalone` it tries to bind port `49374`) → verify `opencode auth list --standalone` as `agent` reports the credential stored → delete the temp export → test a temporary session and clean it up. No change to the 10-rule permission baseline. |
| Heartbeat secret | Generate new value → update Worker secret and credential file → restart/redeploy → verify old secret is rejected. |

Record the verified rotation in the release/security checklist. A rotation is complete only when the
old credential stops working.

## Leak response

1. **Contain and rotate first.** Revoke/rotate the exposed credential; assume it was used.
2. **Assess.** What could the secret access? Review bot messages, agent sessions, and logs for
   unauthorized activity. Restrict the bot/agent and stop the daemon if needed.
3. **Remove from history if needed.** Use `git filter-repo` or GitHub's secret-removal support. The
   protected `main` ruleset blocks force pushes, so the maintainer must coordinate a temporary,
   documented ruleset change. Never rewrite shared branches without telling collaborators.
4. **Purge caches and artifacts** that may contain the value, and check forks if the repository is
   public.
5. **Record the incident** in the private advisory or an internal post-mortem: what leaked, how,
   detection time, rotation time, follow-up guards.
6. **Add a guard** if the leak class was not caught (update `.gitleaks.toml`, hook, or workflow).

If you find a secret belonging to this project in a public place, do not copy it into an issue.
Report it privately through [`SECURITY.md`](../SECURITY.md).
