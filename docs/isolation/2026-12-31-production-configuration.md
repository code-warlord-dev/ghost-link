# Production configuration applied (2026-12-31)

- **Date:** 2026-12-31
- **Status:** production configuration decisions applied on the target host (Issue #74):
  `/etc/opencode/opencode.json` now uses the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule permission
  baseline from [`deploy/opencode/opencode.json`](../../deploy/opencode/opencode.json) unchanged;
  the owner's active OpenCode Go OAuth credential was imported into the isolated `agent` OpenCode
  data store; the current bot token was kept without rotation; hybrid systemd enablement keeps
  `opencode.service` enabled and active at boot while `ghost-linkd.service` stays disabled and
  inactive for manual handoff starts; the owner's local Telegram TUI bridge remains active and owns
  the bot by default; and all trusted project directories were configured with ACLs and scoped git
  `safe.directory` entries (8 trusted projects total, including the existing test project). A
  bounded manual GhostLink window with the real provider, bridge handoff, and real projects is
  still the final production-validation step; no full production-readiness claim is made.
- **Environment:** Linux x86_64 target host with systemd; separate OS users `ghostlink` (daemon)
  and `agent` (OpenCode); OpenCode 2.7.0 listening only on loopback `127.0.0.1:4096`; separate
  systemd units `opencode.service` and `ghost-linkd.service` with unit hardening unchanged; owner's
  local Telegram TUI bridge active as the default bot-token poller; the pre-existing unrelated
  OpenCode instance on loopback port `49374` was left untouched.
- **Scope:** provider/model configuration, provider credential import, provider prompt probe,
  bot-token decision, systemd enablement decision, trusted project configuration and ACLs,
  configuration validation, backups, and documentation. No runtime code, systemd unit files,
  scripts, services beyond the enablement decision, or host hardening were changed.
- **Credentials/privacy:** no token, OAuth value, password, Basic auth header, allowlist/user ID,
  owner chat ID, username, hostname, personal path, project name/path, session ID, or private
  message content is recorded. Raw logs and temporary root-only backups remain outside the
  repository. The only quoted probe string is the synthetic marker `GHOSTLINK_PROBE_OK`.

## Provider and permission baseline

- `/etc/opencode/opencode.json` now selects the built-in OpenCode Go provider model
  `opencode-go/deepseek-v4.1-flash`; there is no custom `providers` block and no mock provider
  block remains.
- The `permissions` array is exactly the 10-rule baseline from
  [`deploy/opencode/opencode.json`](../../deploy/opencode/opencode.json) unchanged: `read *`
  allow with `*.env`/`*.env.*` deny, `edit *` and `shell *` ask, `shell git status *` allow,
  `shell git push *` deny, and `external_directory`, `opencode_api`, and `execute` deny. No
  `--auto` and no permission relaxation.
- Root-only config backups made before the changes:
  `/var/backups/ghostlink-4/opencode.json.pre-opencode-free` and
  `/var/backups/ghostlink-4/opencode.json.pre-go-model`. Backup directory stays `0700` and files
  stay root-only; contents are never attached to issues or chat.

## OpenCode Go credential import

- The owner's active `opencode` integration OAuth credential was exported locally from the
  owner's OpenCode profile and staged only briefly as a root-only temporary file.
- It was imported into the isolated `agent` OpenCode data store with
  `opencode auth import --standalone`. The `--standalone` flag is required during import: without
  it the CLI tries to bind the unrelated port `49374`; standalone mode avoids touching it.
- The credential now lives in the agent-owned OpenCode database
  `/var/lib/opencode/data/opencode/opencode.db` (mode `0600` under `/var/lib/opencode` mode
  `0700`). `opencode auth list --standalone` run as `agent` shows `OpenCode Default stored`.
- The root-only temporary export was deleted after import; no secret value was logged, printed,
  committed, or otherwise persisted. An earlier free-tier `opencode/*-free` attempt returned
  `provider.free-limit` because the OpenCode credential was missing, which is why the OpenCode Go
  credential was imported.
- Security nuance: unlike root-only `LoadCredential=` secrets, this provider OAuth token is
  necessarily readable by the `agent` OpenCode process/state (`0600` agent-owned); other OS users
  cannot read it. See [Secrets](../secrets.md#opencode-go-provider-credential-agent-owned) for the
  storage and rotation/re-import outline.

## Provider probe and model catalog

- A direct temporary OpenCode session health/auth probe with the real provider succeeded:
  `finish=stop` and the response contained the synthetic `GHOSTLINK_PROBE_OK` marker. The
  temporary session was deleted afterwards (HTTP 204).
- After the credential import, the model catalog listed 42 models, including
  `opencode-go/deepseek-v4.1-flash`.

## Bot token decision

- The current test bot token was kept without rotation. It was not logged, printed, or published.
  The owner's local Telegram TUI bridge continues to use the same token, so only one poller may
  run at a time.

## Hybrid systemd enablement

- `opencode.service` is **enabled at boot** and **active**, serving OpenCode 2.7.0 on
  `127.0.0.1:4096`; the health endpoint responds and loopback-only binding is unchanged.
- `ghost-linkd.service` remains **disabled and inactive** by explicit hybrid decision. It is
  started manually only in a planned window after stopping the local Telegram TUI bridge, because
  a bot token can have only one long-polling owner.
- The owner's local Telegram TUI bridge remains active and owns the bot by default. Starting
  `ghost-linkd` still requires the coordinated bridge handoff; after stopping `ghost-linkd`, the
  bridge is restored active.
- Unit hardening and unit files are unchanged; only the enablement state of `opencode.service` was
  applied.

## Trusted projects and ACLs

- `/etc/ghostlink/ghost-link.toml` was backed up root-only at
  `/var/backups/ghostlink-4/ghost-link.toml.pre-projects-production`.
- All 7 directories from the owner's projects root were added alongside the existing test project:
  **8 trusted projects total**. Project names and paths are intentionally not listed here or in
  other public documents.
- Traversal (`x`) ACLs were added on the shared projects parent directories for both `agent` and
  `ghostlink`. Each trusted project directory received a recursive `u:agent:rwX` ACL plus a
  default ACL for new files, and `u:ghostlink:x` on the project directory for startup validation.
- Scoped git `safe.directory` entries for the configured project paths were added to
  `/var/lib/opencode/.gitconfig` (never wildcard entries).
- `ghost-linkd --config /etc/ghostlink/ghost-link.toml --check-config` passed as `ghostlink`.
- Known behavior: `/api/model` for a newly configured project path can return 0 models until the
  first session or provider warm-up for that project; this is the documented cold-start catalog
  behavior, not a configuration failure.

## Verification summary

| Check | Observed | Status |
| --- | --- | --- |
| Provider config | `/etc/opencode/opencode.json` uses built-in `opencode-go/deepseek-v4.1-flash`; no `providers` block; mock provider removed | PASS |
| Permission baseline | `permissions` is exactly the 10 rules from `deploy/opencode/opencode.json`; no `--auto`, no relaxation | PASS |
| Backups | Root-only `/var/backups/ghostlink-4/opencode.json.pre-opencode-free`, `opencode.json.pre-go-model`, `ghost-link.toml.pre-projects-production` | PASS |
| Provider credential | Imported with `opencode auth import --standalone` into agent-owned `/var/lib/opencode/data/opencode/opencode.db` (`0600` in `0700`); `opencode auth list --standalone` as `agent` shows `OpenCode Default stored`; root-only temp export deleted | PASS |
| Provider probe | Temporary session prompt with real provider returned `finish=stop` and `GHOSTLINK_PROBE_OK`; session deleted (204); catalog listed 42 models including `opencode-go/deepseek-v4.1-flash` | PASS |
| Bot token | Current token kept (no rotation); never logged or published | DECIDED |
| Hybrid enablement | `opencode.service` enabled and active on loopback `4096` (OpenCode 2.7.0 health OK); `ghost-linkd.service` disabled and inactive for manual handoff start; local bridge active and owns the bot by default | PASS |
| Trusted projects | 8 trusted projects configured (7 from owner's projects root + existing test project); traversal/recursive/default ACLs and scoped `safe.directory` entries applied; `--check-config` passed as `ghostlink` | PASS |
| Cold-start behavior | Newly configured project paths may return 0 models from `/api/model` until the first session/warm-up; documented in runbook | KNOWN |

## Remaining decisions and follow-ups

- **Final production validation:** run a bounded manual `ghost-linkd` window with the real
  OpenCode Go provider, local bridge handoff, and real trusted projects; confirm `/status`,
  `/models` (observing the cold-start warm-up), and a prompt plus permission flow; then stop
  `ghost-linkd` and restore the local bridge active.
- **`opencode.service` stop quirk:** `systemctl stop opencode.service` still reports exit 143 and
  leaves the unit `failed` until `reset-failed`; optional follow-up is `SuccessExitStatus=143`
  without weakening hardening (not applied here).
- **`systemd-inhibit` policy:** the honest denial observed in the Gate G4 probe remains current
  behavior (`exit_code=Some(1)`, no sleep lock); decide whether to keep the honest denial or add a
  narrow polkit permission without weakening unit hardening.
- **Hybrid by design:** `ghost-linkd.service` stays disabled and inactive unless a later decision
  changes the single-poller ownership model.
- **Backlog:** Issue #33 (image attachments) remains in the backlog.
- **No full production-readiness claim:** several follow-ups and the bounded real-provider GhostLink
  validation window remain open.

## Related documents

- [Isolation and sandbox](../isolation.md) — production model, provisioning, and repeat checks.
- [Operator runbook](../runbook.md) — current hybrid state, handoff, triage, and credential hygiene.
- [Secrets and credentials](../secrets.md) — credential storage, OpenCode Go import/rotation, and
  leak response.
- [Configuration](../configuration.md) — TOML and systemd operational behavior.
- [Gate G4 live smoke](2026-12-31-gate-g4-smoke.md) — interactive smoke, sleep/wake, and honest
  `systemd-inhibit` denial.
- [Live Phase 4 redeploy and Gate G4 technical smoke](2026-12-30-live-redeploy-4.md) — target-host
  redeploy, schema migration, and technical smoke.
- [Roadmap](../roadmap.md) — phase status and remaining validation items.
