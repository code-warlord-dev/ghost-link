# Isolation and sandbox

GhostLink treats the OpenCode agent as an untrusted workload. The real security boundary is the OS
user, filesystem permissions/ACLs, and systemd sandboxing; OpenCode permission rules are a
defense-in-depth layer and a usability contract, not the boundary.

> **Status (2026-12-31):** target-host verification is complete and **Gate G1 isolation is closed
> (2026-12-29)**; evidence is in
> [the target-host verification report](isolation/2026-12-29-target-host-verification.md). **Phase 1.3
> live bot run passed (2026-12-29)** with a real test bot token and a mock OpenCode provider, and
> **Phase 1 is complete.** **Phase 3.4 live redeploy completed (2026-12-29)** (main `33445d4`,
> schema v6; [report](isolation/2026-12-29-live-redeploy-3.4.md)). **Phase 4 live redeploy and Gate
> G4 technical smoke completed (2026-12-30):** binary and units updated to main `03df7c2` (Phase
> 4.4), schema migrated v6→v8, and `Type=notify`/watchdog, crash-restart notice, OpenCode reconnect,
> and graceful-stop checks passed; see the
> [Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md). **Gate G4 live
> verification completed (2026-12-31):** interactive owner-driven Telegram smoke, laptop sleep/wake
> recovery, and a live `systemd-inhibit` probe passed; the inhibitor request was honestly denied
> under the hardened service user (exit code 1, no sleep lock held, hardening unchanged) and this
> honest-denial policy is accepted; see the
> [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). **Production configuration
> applied (2026-12-31):** `/etc/opencode/opencode.json` uses the built-in OpenCode Go provider model
> `opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule permission
> baseline unchanged; the OpenCode Go OAuth credential is stored in the agent-owned OpenCode data
> store (`0600` agent-owned, not readable by other OS users); the current bot token was kept without
> rotation; 8 trusted projects (7 from the owner's projects root plus the existing test project)
> are configured with parent traversal, recursive/default `agent` ACLs, `ghostlink` traversal, and
> scoped git `safe.directory` entries; `--check-config` passed as `ghostlink`. Enablement is hybrid:
> `opencode.service` is **enabled at boot and active** on loopback `4096` (OpenCode 2.7.0 health
> OK), while `ghost-linkd.service` remains **disabled and inactive** for manual starts with the
> local Telegram TUI bridge active and owning the bot by default. **Final production validation
> completed earlier on 2026-12-31 (historical; later updated to `4b5f4a1`/schema v9, see Issue #33
> below):** the target host then ran `ghost-linkd` built from main `53d9304`
> (SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`; previous binary
> backup root-only `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`). Startup validation
> initially failed with `ProtectHome=true` because trusted project paths under `/home` were hidden;
> the installed unit was switched to `ProtectHome=read-only` (no bind lines, all other hardening
> lines unchanged, previous unit backup
> `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`), keeping `/home` non-writable
> and relying on OS permissions/ACLs for the owner home, SSH, and non-trusted files. With the local
> bridge handed off, real OpenCode Go validation passed: `/help` lists `/variant`, `/projects`
> lists 8 trusted projects, `/models` returned 42 models including `opencode-go/deepseek-v4.1-flash`,
> `/variant max`/`default` and `/model ...#high` updated `/status`, a synthetic prompt returned
> `GHOSTLINK_REAL_OK` via the outbox, and a real permission card for
> `printf 'ghostlink-real-permission-ok\n'` was approved Once and its answer delivered via the
> outbox; `systemd-inhibit` remained honestly denied (`exit_code=Some(1)`, no sleep lock). After a
> clean stop (`clean_shutdown=1`, schema v8 at that step, `quick_check=ok`) `opencode.service` is
> enabled and active, `ghost-linkd.service` is disabled and inactive, and the local bridge is
> active. See the
> [final production validation report](isolation/2026-12-31-production-validation.md). Issue #80
> added `SuccessExitStatus=143` to the `deploy/systemd/opencode.service` template, and the target
> host's installed unit was updated and verified on 2026-12-31 (Issue #82; root-only backup
> `/var/backups/ghostlink-4/opencode.service.pre-success-exit`): `systemd-analyze verify` passed,
> a requested `systemctl stop opencode.service` ended `inactive`/`Result=success`/
> `ExecMainStatus=143` without `failed`/`reset-failed`, `systemctl start opencode.service`
> returned `active`/`Result=success` and remained `enabled`, and unauthenticated
> `http://127.0.0.1:4096/api/info` returned HTTP 401 (health/auth intact); all other unit lines
> and hardening are unchanged. Final state is `opencode.service` active+enabled,
> `ghost-linkd.service` inactive+disabled, and the local bridge active. The `systemd-inhibit`
> honest-denial policy is accepted (no broad polkit exception; any future narrow polkit exception
> would need security review and live verification). Issue #80 follow-ups are closed;
> `ghost-linkd.service` stays disabled/manual by hybrid design. **Issue #33 image attachments
> completed and live-verified (2026-12-31):** daemon support merged in main `4b5f4a1` (PR #84;
> schema v9 metadata-only columns) and release `ghost-linkd` built from `4b5f4a1` (SHA256
> `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) was deployed to the target
> host with root-only backups `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
> `/var/backups/ghostlink-4/ghost-link.db.pre-v9`; SQLite migrated v8→v9 preserving rows (pre
> counts inbox 62, chat_state 1, runs 22, pending_actions 10, pending_forms 3, queued_prompts 0,
> outbox 50, runtime_state 3; active runs 0; `quick_check` ok before/after). The owner's local
> Telegram TUI bridge outside the repository was updated for images both directions and
> live-verified (Telegram→TUI photo/image document ≤10 MiB; TUI→Telegram `sendPhoto` up to 4
> images per message; no echo; 31 loopback bridge tests), and the GhostLink bot live-verified a
> real synthetic-caption JPEG photo with the real OpenCode Go provider through the durable outbox
> plus a real `shell` permission Once flow; SQLite keeps metadata only and journal scans found 0
> base64/data URLs. Final state: `opencode.service` enabled+active (health 401),
> `ghost-linkd.service` disabled+inactive (hybrid manual), local bridge active, schema v9. Limits:
> one image per Telegram message, ≤10 MiB, JPEG/PNG/WebP only; no albums, voice/PDF/other docs,
> or outbound bot images. Issue #33 is complete; no mandatory image work is pending, and optional
> Phase 5 Cloudflare heartbeat remains optional/not implemented. See the
> [image attachments live report](isolation/2026-12-31-image-attachments-live.md).
>
> **P0.1 media deploy and live verification completed (2027-01-02):** release `ghost-linkd` built
> from main `f5d64a4` (albums, PDF, opt-in voice; later docs-only guide `361124c` did not alter
> code; SHA256 `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`) was deployed to
> the target host with root-only backups
> `/var/backups/ghostlink-4/ghost-linkd.pre-f5d64a4`,
> `/var/backups/ghostlink-4/ghost-link.toml.pre-media`, and
> `/var/backups/ghostlink-4/ghost-link.db.pre-media`; schema remained v9 with no migration,
> hardening/config/unit/OpenCode 10-rule permission baseline were unchanged (no `--auto`), and the
> production provider model remains `opencode-go/deepseek-v4.1-flash`. `pdftotext` 26.12.0 was
> verified executable/working as `ghostlink` under service hardening. Synthetic live verification
> passed for a two-image album accepted as one ordered prompt and a 622-byte synthetic PDF with 47
> extracted characters, both delivered through the durable outbox; cleanup recorded
> `clean_shutdown=1`, active runs 0, outbox 56 rows all done, schema v9, attachment metadata rows 7
> (`image:3`, `pdf:2`, `voice:2`), bad payload/base64/data-URL counts `[0,0,0]`, 0 journal payload
> findings, and passing privileged/owner read-only health checks. Voice live verification was
> **not** completed: the temporary probe failed (HTTP 404 then empty/transient timeout), the owner
> postponed voice, and config was reverted to pre-media without `[voice]` (`640 root:ghostlink`,
> `voice_enabled=false`); voice remains disabled by default/not live-verified and requires explicit
> opt-in plus a separate live gate before enabling. Final state: `opencode.service` enabled+active
> (unauth loopback health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), owner local
> bridge active. The host remains `f5d64a4`/schema v9 while repository main `4eec820` includes the
> P0.1 report and ADR-0007 P1.1–P1.6 code/tests plus P1.7 repository-side readiness (Issue #128:
> `--mode cutover` health-check and cutover/reboot/fallback/rollback runbook), pending deploy;
> P1.5 manual mirror smoke/P1.6 pilot checklist, actual P1.7 host deploy/cutover/fallback script
> update/reboot/rollback smoke, P1.8 security gate, and P2.1–P2.3 remain pending the owner's
> local-admin window; optional Phase 5 is optional/not implemented. Bounded synthetic verification
> only, not full production readiness. See the
> [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).
>
> **Issue #93 multi-image albums (2026-12-31, repository code/tests; deployed and live-verified in P0.1 on 2027-01-02):**
> allowlisted private-chat Telegram media groups (`media_group_id`, 1–10 photos or
> JPEG/PNG/WebP image documents, 10 MiB per image / 30 MiB decoded total) are collected in memory
> across adjacent polls with 750 ms idle debounce / 3 s max wait, ordered by `message_id`, and
> dispatched atomically as one no-retry OpenCode prompt (ordered `files`, `MAX_PROMPT_FILES = 10`,
> combined captions or plural fallback) or one static refusal. Any unsupported item, >10 items,
> oversized/mismatched/download-failed item refuses the whole album with no OpenCode call/run or
> retry; strangers/groups remain silent; inbox-before-ack for rate-limit-admitted items (I15-dropped items are acknowledged without inbox rows) and duplicate/no-replay rules hold;
> stale/busy/queued paths keep only safe metadata lists and download only at dispatch. SQLite
> schema remains v9 with no migration (`attachment_json` v2 list, legacy v9 single-image object
> decoded as one item; metadata-only DB/logs/Debug). No host/deploy/config changes were made;
> PDF and voice followed as separate atomic Issues/PRs. No full production-readiness claim is made.
>
> **Issue #94 single PDF documents (2026-12-31, repository code/tests; deployed and live-verified in P0.1 on 2027-01-02):**
> allowlisted private-chat single non-album `application/pdf` documents up to 10 MiB are
> downloaded with the existing bounded `getFile`/file endpoint path, validated by `%PDF-` magic,
> and extracted locally with fixed-argv no-shell `pdftotext` (cleared env + minimal `PATH`, null
> stdin/stderr, 10 s timeout with kill+reap, service-private `0600` temp file removed on every
> path, 1 MiB stdout cap, 100,000-char UTF-8 cap with fixed truncation marker, control stripping,
> first 100 pages) into a transient delimiter-wrapped prompt section with no `files` entry; raw
> PDF pass-through and PDF-in-album are rejected. Metadata-only stale/busy/queued paths download/
> extract only at dispatch; failures are static refusals/notices with no retry; schema remains v9
> (`attachment_json` v2 list with kind `pdf`, legacy single-image decode preserved; no extracted
> text/PDF bytes/base64 in DB/logs/Debug). The extractor is injectable in tests so CI does not
> require `poppler-utils`; deployment must verify `pdftotext -v` (preferably as the hardened
> `ghostlink` service user) before enabling PDF support — no packages or host config were changed
> automatically and a missing binary yields the static extraction refusal. No full
> production-readiness claim is made.
>
> **Issue #95 opt-in voice messages (2026-12-31, repository code/tests; deployed in P0.1 on 2027-01-02, disabled/not live-verified):**
> allowlisted private-chat single non-album Telegram `voice` messages (Ogg/Opus, 10 MiB max,
> 1–300 s, `OggS` + `OpusHead` within first 64 bytes, optional `audio/ogg` MIME) are supported
> only with explicit `[voice] transcription_model = "<provider>/<model>"`; absent/empty disables
> voice and returns `Voice messages are not enabled.` with no download/catalog/transcription/
> prompt/run/retry. Fresh/confirmed/queued dispatch validates the exact enabled audio-capable
> chat/transcription model in the location-scoped project catalog before download, then performs
> one no-retry 60 s-bounded `POST /api/experimental/generate/transcription` call with transient
> base64 Ogg/Opus audio and redacted `Debug`/errors; response text is trimmed, non-empty, and
> ≤20,000 chars or refused statically. The transcript is transient prompt text as-is (no `files`),
> never stored in SQLite/logs/`Debug`, and never executes slash commands/forms; busy/stale/queued
> paths store only safe Voice metadata (no transcript) and transcribe once at dispatch with static
> refusals/no retry on failures. `audio` music files, voice in albums, local STT/Whisper, host/
> deploy/config changes, and outbound bot voice remain out of scope; schema stays v9
> (`attachment_json` v2 kind `voice` with `duration_secs`, no filename; legacy decode preserved).
> Production voice stays disabled and postponed: the P0.1 temporary probe failed (HTTP 404 then
> empty/transient timeout) and config was reverted to pre-media without `[voice]`; no voice live
> verification passed, and explicit opt-in plus a separate live gate remain required. No full
> production-readiness claim is made.
>
> **Issue #109 schema v10 state scaffolding (2027-01-02, repository code/tests; host not yet
> deployed):** schema v10 adds metadata-only `chat_settings` (`pult` default / `bridge`),
> `session_aliases`, and session-aware `bridge_cursors` tables via a transactional v9→v10 migration
> gated by a mandatory verified pre-migration backup at `<db_path>.pre-v10.bak` (mode `0600`,
> read-only schema/integrity/quick/row-count verification) with post-migration
> `quick_check`/`integrity_check`, row-count preservation, and legacy `attachment_json` decode
> checks that roll back to schema 9 on failure; health-check defaults to expected schema 10 with
> `--expected-schema 9` supported for rollback/transition. That schema step itself added no
> daemon behavior; later repository issues use the tables without schema changes: rate limits
> (#117), menu lifecycle (#119), pult/bridge `/mode` (#121), reverse-mirror cursor metadata
> (#123/P1.5), and chat-scoped session aliases/switch markers (#125/P1.6). No host/deploy/config/
> unit/model operation was performed and the target host remains release `f5d64a4`/schema v9
> until the separate deploy step.
>
> **Issue #117 ingress rate limits (2027-01-02, repository code/tests; not yet deployed):**
> optional strict `[rate_limits]` configuration with defaults `enabled = true`,
> message 20/30 per minute, callback 12/12, emergency 5/5, capacities 1–1000, refills
> 1–10,000/min, fail-fast validation and safe summary (no raw invalid values), config file +
> restart only with `enabled = false` rollback. Memory-only bounded token buckets per
> `(from_id, chat_id)` for Message/Callback/Emergency streams use continuous per-second refill,
> injectable test clock, 512-entry bounded maps with GC/eviction, album group one-token
> reservations `(chat_id, media_group_id)` with 15 s denied TTL (no partial inbox), and at most
> one static content-free warning per chat per 60 s (silent callback drops). Limits run after
> allowlist/private admission and duplicate `update_id` check and before inbox/parse/backend/
> actions; over-limit updates advance offsets and are dropped without content logs or schema
> change; `/cancel`/`/stop` (optional `@bot`) use Emergency. No host/deploy/config/unit/model
> changes; the target host remains release `f5d64a4`/schema v9 until the P1.1 deploy step. No
> full production-readiness claim is made.
>
> **Issue #119 scoped command-menu lifecycle (2027-01-02, repository code/tests; not yet
> deployed):** `ghost-link-tg` adds chat-scoped `setMyCommands`/`deleteMyCommands` with positive
> chat ID and command/description validation before network; `ghost-linkd::menu` syncs/clears the
> menu only for positive allowlisted owner private chats with a 5 s total best-effort budget,
> static error-kind/status logging (no chat IDs/tokens/descriptions), startup never fails on menu
> errors, and graceful shutdown clears the menu before `clean_shutdown=1`/exit 0. Crash/SIGKILL can
> leave the scoped menu until next daemon start or the P1.7 fallback clear (fallback script update
> and smoke pending the owner's local-admin window). No host/deploy/config/unit/model changes; the
> target host remains release `f5d64a4`/schema v9 until the P1.1 deploy step. No full
> production-readiness claim is made.
>
> **Issue #121 pult/bridge modes (2027-01-02, repository code/tests; not yet deployed):**
> per-chat `pult` (default) / `bridge` via strict `/mode` in both modes on the Message rate-limit
> stream; commands parsed by daemon in both modes with static unknown-slash replies; bridge
> without a bound session gives static `/resume`/`/new` guidance before media/backend/session/run/
> queue actions; bound bridge input uses the existing daemon pipeline for the exact trusted session
> with the plain-text final-line marker `└─ Отправлено из Telegram` appended transiently at dispatch
> (never stored in SQLite/logs with content); durable outbox final answers/notices; `/status`/
> `/help` live mode/project/session/mirror fields (no paths); menu includes `/mode` in both
> modes. Bounded reverse TUI→Telegram mirror (P1.5, Issue #123) and aliases/switch markers
> (P1.6, Issue #125) are implemented separately below; P1.7 repository-side readiness (Issue #128:
> `--mode cutover` health-check and cutover/reboot/fallback/rollback runbook) is implemented, while
> actual host cutover/fallback script update/reboot/rollback smoke remain pending the owner's
> local-admin window. No OS permissions, ACLs, systemd hardening, paths, schema, model, unit, or
> host changes; target host remains `f5d64a4`/schema v9. No full production-readiness claim is
> made.
>
> **Issue #123 bounded reverse mirror (2027-01-02, repository code/tests; not yet deployed):**
> optional strict `[bridge]` config (`mirror_poll_ms` 750–5000 default 1000,
> `max_concurrent_mirrors` 1–32 default 4, `instance_label` 1–32 safe ASCII default `GhostLink`)
> with fail-fast validation/no raw-value echo/safe summary and redacted allowlist/paths Debug;
> OpenCode user `files` parsing with redacted `SessionMessage`/`SessionFile` Debug and tolerant
> archived markers; Telegram multipart `sendPhoto` validation/redaction; daemon shared mirror
> state/control and bounded worker polling only allowlisted positive private bridge chats with
> bound safe sessions (idle sessions mirror, pult never polls), session-aware `bridge_cursors`
> metadata bootstrap/resume/session-switch, user-only text/images (JPEG/PNG/WebP, ≤4 valid,
> ≤10 MiB decoded, MIME+magic, base64 length bound), echo/assistant skip, HTML-escaped chunks
> ≤4000 UTF-16 with escaped configured signature, caption budget ≤1000, exact project/session
> availability check, one static pause notice with explicit `/resume`/`/new`/`/mode` resume,
> bounded backoff/concurrency/shutdown, direct best-effort sends with no mirror payload in
> SQLite/outbox/logs/`Debug`. `/status` and `/help` report live `Mirror: disabled|active|paused:
> session unavailable` without paths. No OS permissions, ACLs, systemd hardening, paths, schema,
> model, unit, host/deploy, voice, or hardening changes; target host remains `f5d64a4`/schema v9
> and the mandatory manual mirror smoke remains pending P1.7/deploy. No full production-readiness
> claim is made.
>
> **Issue #125 session aliases and switch markers (2027-01-02, repository code/tests; not yet
> deployed):** chat-scoped aliases use existing schema v10 `session_aliases` metadata only
> (trusted project config key, validated safe session ID, alias `[a-z0-9][a-z0-9_-]{0,31}`,
> timestamps; no content/paths/titles/base64); strict `/alias <name> [session-id]`, `/aliases`,
> `/unalias <name>` parsing with static errors and `/resume <alias|session-id>` alias-first
> resolution with other-project rejection and alias-over-session-ID precedence. Save/resolve
> validates safe session ID, OpenCode `get_session` success, non-archived target, and exact
> `location.directory` equality with the current trusted project configured path (no
> canonicalization, no user paths); validation/collision/cross-project/store failures are static,
> save nothing, and never change binding. `/sessions`/`/status`/`/help` show safe alias plus
> bounded short ID (first 8 ASCII chars) with no paths/titles leaks; aliases remain chat/project
> scoped. Successful `/project` changes, `/resume`, `/new`/automatic pult session creation, and
> actual `/mode` changes enqueue exactly one plain-text switch marker
> `─── переключено на <project> / <label> ───` (trusted project key; alias or short ID or `none`)
> through the durable outbox FIFO before the reply; failed/blocked/no-op/same-mode commands and
> alias CRUD/list emit none. Markers never enter OpenCode prompts/captions/queued/pending/inbox;
> logs contain only static events without marker text/project/alias/session labels; terminal
> outbox payloads are scrubbed. No OS permissions, ACLs, systemd hardening, paths, schema, config,
> model, unit, host/deploy, voice, or hardening changes; target host remains `f5d64a4`/schema v9
> and P1.5/P1.6 manual smoke remains pending P1.7/deploy. No production-readiness claim is made.
>
> The production
> templates and the root-free bubblewrap development sandbox remain in place
> ([bubblewrap sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md)). See
> [Gate G1 status](#gate-g1-status).

## Trust boundary and OS users

```text
Telegram ──HTTPS──▶ ghost-linkd  [ghostlink OS user]
                         │ 127.0.0.1 + HTTP Basic auth
                         ▼
                    opencode serve  [agent OS user]
                         │ only allowed projects via ACLs
                         ▼
                 project files + OS permissions
```

| Principal | Kind | Runs | Must be able to | Must not be able to |
| --- | --- | --- | --- | --- |
| `ghostlink` | Dedicated system user/group | `ghost-linkd` | Read `/etc/ghostlink/ghost-link.toml`, write `/var/lib/ghostlink`, reach Telegram outbound and OpenCode on loopback, receive its credentials via `LoadCredential=` | Read owner home/`~/.ssh`, other unrelated projects, or agent state unless explicitly required for configuration validation |
| `agent` | Dedicated system user/group | `opencode serve` | Read `/etc/opencode/opencode.json`, write `/var/lib/opencode`, read the OpenCode password via its own `LoadCredential=`, read/write the explicitly allowed project directories | Read `/etc/ghostlink`, `/etc/ghostlink/credentials`, `/etc/opencode/credentials`, `/var/lib/ghostlink`, owner home/`~/.ssh`, or any non-allowed project |
| Human owner | Interactive login user | Editor, terminals, maintenance | Own projects and personal files | Run `opencode serve` as themselves or share their login account with the agent |

`agent` must not be in the `ghostlink` group and should have no supplementary groups beyond its own
primary group. The services run from separate systemd units and separate OS users; the daemon and
agent never share a process user, home directory, or credential directory.

## Filesystem layout and permissions

The templates assume the following production layout. Adjust project roots to the real host, but keep
the separation:

| Path | Owner:Group | Mode | Purpose |
| --- | --- | --- | --- |
| `/usr/local/bin/ghost-linkd` | `root:root` | `0755` | GhostLink daemon binary |
| `/usr/local/bin/opencode` | `root:root` | `0755` | Pinned OpenCode 2.7.0 binary |
| `/etc/ghostlink` | `root:ghostlink` | `0750` | Daemon config directory; not readable by `agent` |
| `/etc/ghostlink/ghost-link.toml` | `root:ghostlink` | `0640` | Non-secret allowlist, project list, loopback URL, timeouts |
| `/etc/ghostlink/credentials` | `root:root` | `0700` | Root-only source files for daemon credentials |
| `/etc/ghostlink/credentials/telegram_bot_token` | `root:root` | `0600` | Telegram bot token source for `LoadCredential=` |
| `/etc/ghostlink/credentials/opencode_password` | `root:root` | `0600` | OpenCode password source for the daemon `LoadCredential=` |
| `/var/lib/ghostlink` | `ghostlink:ghostlink` | `0700` | Daemon `StateDirectory`; SQLite database (`ghost-link.db`), lock file, and daemon state (`UMask=0077`) |
| `/etc/opencode` | `root:root` | `0755` | OpenCode configuration directory (non-secret config only) |
| `/etc/opencode/opencode.json` | `root:root` | `0644` | Baseline permissions from [`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json) plus non-secret OpenCode Go model selection (`opencode-go/deepseek-v4.1-flash`) |
| `/etc/opencode/credentials` | `root:root` | `0700` | Root-only source directory for the OpenCode credential |
| `/etc/opencode/credentials/opencode_password` | `root:root` | `0600` | OpenCode password source for the agent service `LoadCredential=` |
| `/var/lib/opencode` | `agent:agent` | `0700` | Agent `StateDirectory` (`HOME`, data, state, cache) |
| `/var/lib/opencode/data/opencode/opencode.db` | `agent:agent` | `0600` | OpenCode Go provider OAuth credential; necessarily readable by the `agent` OpenCode process/state, not readable by other OS users |
| `/var/lib/opencode/.gitconfig` | `agent:agent` | `0600` | Optional scoped git `safe.directory` entries for trusted projects owned by the human owner |
| `/srv/projects/<name>` | `owner:owner` | `0750` + ACL | Allowed project; explicitly granted to `agent` via ACL or ownership |
| `/etc/systemd/system/ghost-linkd.service` | `root:root` | `0644` | Installed copy of [`deploy/systemd/ghost-linkd.service`](../deploy/systemd/ghost-linkd.service) |
| `/etc/systemd/system/opencode.service` | `root:root` | `0644` | Installed copy of [`deploy/systemd/opencode.service`](../deploy/systemd/opencode.service) |

Notes:

- `/etc/opencode` is the OpenCode configuration directory: OpenCode resolves it as
  `$XDG_CONFIG_HOME/opencode`. The `opencode.service` template sets `XDG_CONFIG_HOME=/etc` (not
  `/etc/opencode`), so OpenCode reads `/etc/opencode/opencode.json` while `/etc` stays read-only
  under `ProtectSystem=full`. Setting `XDG_CONFIG_HOME=/etc/opencode` makes OpenCode try to create
  `/etc/opencode/opencode`, which fails with `EROFS` on the read-only `/etc` (see
  [target-host verification](isolation/2026-12-29-target-host-verification.md#template-defect-and-fix)).
- Projects owned by the human owner but made writable for `agent` via ACL still trigger git's
  "dubious ownership" check. Give `agent` a **scoped** `safe.directory` entry per trusted project
  in `/var/lib/opencode/.gitconfig` (never `*`); see
  [step 5](#5-grant-access-to-allowed-projects-only) for the command. Without it, `git status`
  fails even though the ACL grants access.
- Git operations performed by `agent` (including index refreshes) can rewrite `.git/index` or
  other repository files with `agent:agent` ownership instead of the human owner. Restore or
  coordinate ownership for affected files (for example `git status` cleanup and a targeted
  `chown` of `.git/index`), or use a suitable shared group; do not blindly run `chown -R` on the
  project. Default ACL entries cover permissions for new files, not ownership.
- Files inside an allowed project, including `.env` and `.env.*`, are OS-readable by `agent` (and
  writable where the ACL grants `rwX`); OS isolation does not hide allowed project files from the
  agent. The OpenCode `read *.env` / `read *.env.*` deny rules are the only guard for those files.
  Keep secrets that must not be exposed to the agent outside allowed project directories.
- The root-only `telegram_bot_token` is the current test bot token, kept without rotation on
  2026-12-31 (never logged or published). `/etc/opencode/opencode.json` now uses the built-in
  OpenCode Go provider model `opencode-go/deepseek-v4.1-flash`; the mock provider was removed and no
  custom `providers` block is present. The 10-rule permission baseline is unchanged. The OpenCode Go
  OAuth credential lives in the agent-owned `/var/lib/opencode/data/opencode/opencode.db` (`0600`
  under `/var/lib/opencode` `0700`) because the `agent` OpenCode process must read it; unlike
  root-only `LoadCredential=` secrets, other OS users still cannot read it. Root-only backups are
  in `/var/backups/ghostlink-4` (`opencode.json.pre-opencode-free`, `opencode.json.pre-go-model`,
  `ghost-link.toml.pre-projects-production`, `ghost-linkd.pre-53d9304`,
  `ghost-linkd.pre-4b5f4a1`, `ghost-link.db.pre-v9`, `ghost-linkd.service.pre-projects-bind`,
  and `opencode.service.pre-success-exit`). The installed
  units were updated in the 2026-12-30 Phase 4 redeploy and exercised by the 2026-12-31 Gate G4
  live smoke; during the 2026-12-31 final validation the installed `ghost-linkd.service` switched
  to `ProtectHome=read-only` (all other hardening lines unchanged) and the deployed binary then
  became main `53d9304` (SHA256
  `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`). The repository
  `opencode.service` template gained `SuccessExitStatus=143` in Issue #80, and the installed
  target-host `opencode.service` was updated and verified on 2026-12-31 (Issue #82; backup
  `opencode.service.pre-success-exit`; `systemd-analyze verify` passed; stop
  `inactive`/`Result=success`/`ExecMainStatus=143`; start `active`/`Result=success`+`enabled`;
  health HTTP 401). Later on 2026-12-31 Issue #33 deployed release `ghost-linkd` from main
  `4b5f4a1` (SHA256
  `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`) and migrated the database
  v8→v9 preserving rows (installed `ghost-linkd.service` unchanged at `ProtectHome=read-only`).
  On 2026-12-31 `opencode.service` is enabled at boot and active, while
  `ghost-linkd.service` is disabled and inactive for manual starts with the local Telegram TUI
  bridge active and owning the bot by default (hybrid decision), and the deployed schema is v9.
  See the [production configuration report](isolation/2026-12-31-production-configuration.md),
  the [final production validation report](isolation/2026-12-31-production-validation.md), and
  the [image attachments live report](isolation/2026-12-31-image-attachments-live.md).
- `LoadCredential=` reads source files as root and exposes a read-only copy under
  `$CREDENTIALS_DIRECTORY` to the unit's user. The root-only credential files are never read directly
  by `ghost-linkd` or `opencode`; the daemon reads only its exposed copies
  (`$CREDENTIALS_DIRECTORY/telegram_bot_token` and `$CREDENTIALS_DIRECTORY/opencode_password`).
- The OpenCode agent process learns its own server password, which is expected. It must not be able
  to read the Telegram bot token, the daemon's credential copy, `/etc/ghostlink`, or
  `/var/lib/ghostlink`.
- `ghost-linkd` validates configured project directories at startup, so the `ghostlink` user needs
  traversal (`x`) on the parent directories of configured projects even though it does not need to
  read project contents. Prefer a shared parent such as `/srv/projects` rather than projects under
  the owner's home directory, which requires opening traversal on home directories.
- Grant `agent` access only to the exact project directories listed in `ghost-link.toml`. Use ACLs
  for selected projects instead of group membership on a broad directory. Project directories may
  live under `/home/owner`, which is why `opencode.service` omits `ProtectHome` and
  `ghost-linkd.service` uses `ProtectHome=read-only` instead of `ProtectHome=true`: under
  `ProtectHome=true`, `/home` becomes an inaccessible tmpfs and startup validation fails with
  `project <name> path must be an existing directory` (bind mounts did not help). With
  `ProtectHome=read-only`, `/home` remains non-writable and can be traversed only where OS
  permissions/ACLs allow it (`ghostlink` has only `x` on shared project parents/project
  directories, no read on contents), so the owner home, SSH files, and non-trusted files remain
  protected by OS permissions/ACLs. All other `ghost-linkd` hardening lines are unchanged.
- The SQLite directory is created by `StateDirectory=ghostlink` (`0700`) and files are created with
  `UMask=0077`, so the database is `0600` owned by `ghostlink`. Keep backups restrictive too.
- Credential source files must be root-only and must exist before starting the units; systemd refuses
  to start a unit when a `LoadCredential=` source is missing.

## OpenCode permission baseline

[`deploy/opencode/opencode.json`](../deploy/opencode/opencode.json) is the production permission
baseline for OpenCode 2.7.0. It contains no secrets, model, or provider settings. Deployment merges
its `permissions` array into `/etc/opencode/opencode.json` together with trusted non-secret
model/provider configuration and **must not relax** these rules:

- `read *` allow, then `read *.env` deny and `read *.env.*` deny;
- `edit *` ask and `shell *` ask;
- `shell git status *` allow and `shell git push *` deny;
- `external_directory *` deny, `opencode_api *` deny, and `execute *` deny.

Rules are appended after each agent's built-in rules and the last matching rule wins. Use
`GET /api/agent?location[directory]=<project>` to inspect the effective list. Do not use `--auto`, and
do not enable environment variables or modes that bypass `ask`/`deny`. The production
`/etc/opencode/opencode.json` applied on 2026-12-31 keeps exactly these 10 rules unchanged; only the
built-in OpenCode Go provider/model selection changed and the mock provider was removed (see the
[production configuration report](isolation/2026-12-31-production-configuration.md)).

The baseline behavior was verified with real OpenCode 2.7.0 tool calls inside a bubblewrap
development sandbox; see [the sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md). In
particular, `execute` deny removes the Code Mode tool from the advertised tool list, and
`opencode_api` deny blocks `fetch("opencode:///api/info")` even when a session temporarily allows
`execute`. `external_directory` covers file tools (`read`/`edit`/`write`), not arbitrary shell file
arguments: an approved `shell` command still runs under the OS sandbox and fails if the path is
absent. The OS user/ACL boundary and a separate git worktree or filesystem snapshot are the rollback
and containment mechanisms.

## Systemd units

Templates live under [`deploy/systemd/`](../deploy/systemd/):

- [`ghost-linkd.service`](../deploy/systemd/ghost-linkd.service) runs as `ghostlink:ghostlink`, reads
  `/etc/ghostlink/ghost-link.toml`, uses `StateDirectory=ghostlink`/`StateDirectoryMode=0700`,
  `UMask=0077`, wires `LoadCredential=telegram_bot_token:/etc/ghostlink/credentials/telegram_bot_token`
  and `LoadCredential=opencode_password:/etc/ghostlink/credentials/opencode_password`, and applies
  hardening (`NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=strict`,
  `ProtectHome=read-only`, kernel/control-group protections, `RestrictAddressFamilies=AF_INET
  AF_INET6 AF_UNIX`, empty capability sets). `ProtectHome=read-only` is needed because trusted
  project paths under `/home` must be traversable for startup validation; `/home` remains
  non-writable and OS permissions/ACLs protect the owner home, SSH files, and non-trusted files
  (`ghostlink` has only traversal `x` on shared project parents/project directories). The
  repository template was synced with the installed unit after the 2026-12-31 validation fix; no
  bind mounts are used and all other hardening lines are unchanged. The daemon runtime reads
  `$CREDENTIALS_DIRECTORY/telegram_bot_token` and
  `$CREDENTIALS_DIRECTORY/opencode_password`. Keep the `LoadCredential=` lines in the deployed unit
  and create the credential files before starting it; systemd refuses to start when a source is
  missing.
  The unit uses `Type=notify`, `NotifyAccess=main`, `WatchdogSec=60`, `TimeoutStartSec=30`,
  `TimeoutStopSec=20`, `Restart=on-failure`, and `RestartSec=5`: the daemon sends `READY=1` after
  startup is ready, `WATCHDOG=1` about every 20 seconds, and `STOPPING=1` on SIGTERM/SIGINT, and
  exits 0 after a graceful stop (which systemd does not restart). `AF_UNIX` is also required for
  notify datagrams and the best-effort `systemd-inhibit` request; do not remove it or other
  hardening lines. The daemon may spawn `systemd-inhibit --what=sleep --who=GhostLink
  --why="Active OpenCode run" --mode=block cat` while a run is active, with a cleared child
  environment and piped stdin. Under the hardened service user, polkit may deny the logind
  inhibitor request: this is best-effort, logged with a sanitized static warning, and never blocks
  runs. The accepted policy is to keep the observed honest denial (`exit_code=Some(1)`, no sleep
  lock, runs unaffected, hardening unchanged) rather than add a broad polkit exception; verify it
  manually on the target host (see below) and do not weaken unit hardening. A future narrow polkit
  exception would require security review and live verification.
- [`opencode.service`](../deploy/systemd/opencode.service) runs as `agent:agent` in
  `/var/lib/opencode` with isolated `HOME`/XDG paths. It sets `XDG_CONFIG_HOME=/etc` so OpenCode
  resolves its config directory as `$XDG_CONFIG_HOME/opencode` → `/etc/opencode` and reads
  `/etc/opencode/opencode.json` while `/etc` stays read-only under `ProtectSystem=full`. It runs
  `/usr/local/bin/opencode serve --hostname 127.0.0.1 --port 4096` (never `--auto`), and injects the
  password from
  `LoadCredential=opencode_password:/etc/opencode/credentials/opencode_password` into
  `OPENCODE_PASSWORD` before `exec`. It stays `Type=simple` with `Restart=on-failure`/`RestartSec=5`
  and no `WatchdogSec` because OpenCode 2.7.0 does not implement `sd_notify`. The template sets
  `SuccessExitStatus=143` (Issue #80) so a requested stop (OpenCode 2.7.0 exits 143 on SIGTERM)
  ends `inactive`/`Result=success` instead of failed until `reset-failed`; this was applied to the
  target-host installed unit and verified on 2026-12-31 (Issue #82; root-only backup
  `/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze verify` passed,
  stop ended `inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`, start
  returned `active`/`Result=success` and remained `enabled`, unauthenticated `/api/info` returned
  HTTP 401; all other lines/hardening unchanged). After an OpenCode
  restart, `ghost-linkd` reconnects its SSE stream and reconciles active runs and open confirmations.
  It hides daemon paths with
  `InaccessiblePaths=/etc/ghostlink /var/lib/ghostlink`, uses `ProtectSystem=full` (keeps project
  directories writable where OS permissions allow), omits `ProtectHome` so projects under `/home` can
  work, and keeps the remaining hardening flags. Project directories are granted separately via
  ownership/ACLs; the unit does not hardcode project paths.

## Read-only hybrid health check

[`scripts/health-check.py`](../scripts/health-check.py) provides repeatable read-only checks for
both deployment modes: `--mode hybrid` (default; current host) verifies `opencode.service`
active+enabled, `ghost-linkd.service` disabled/manual, and single-poller state with the owner's
local Telegram TUI bridge (both active fails; manual window and no-poller states warn). `--mode
cutover` (post-cutover/reboot) verifies `opencode.service` and `ghost-linkd.service` both
active+enabled, the owner bridge inactive+disabled (unavailable user bus SKIPs safely), and
`ghost-linkd.service` as sole poller (both active fails as token polling conflict; fallback bridge
or no poller warns). Both modes check unauthenticated loopback `/api/info` requiring HTTP 401
with a JSON object, and optional SQLite checks opened with `mode=ro` (schema default 10 with
`--expected-schema 9` rollback/transition, `quick_check`, `clean_shutdown` consistency, aggregate
run/outbox counts, and attachment metadata base64/data URL pattern scan). `--skip-systemd` and
`--skip-bridge` SKIP their respective topology checks. It never starts/stops services, writes the
database, uses `sudo` internally, or prints secrets, IDs, rows, content, paths, or raw exception
text. On 2026-12-31 the owner-level read-only checks passed on the target host, and an authorized
local-admin privileged read-only DB check (`--skip-bridge --db`, SQLite `mode=ro`) also passed:
schema 9, `PRAGMA quick_check` ok, `clean_shutdown` consistent with the inactive/disabled daemon,
active runs 0, outbox pending/sending 0, and attachment metadata rows 1 with 0 base64/data URL
patterns (exit 0; no DB writes, service/config/unit changes, or secrets). Cutover-mode support and
the P1.7 runbook section are repository-side readiness only (Issue #128); actual host
cutover/reboot/fallback smoke remains pending the owner's local-admin window. Optional DB
failure/leak cases remain covered by unit tests with temporary SQLite databases. See the
[hybrid health check report](isolation/2026-12-31-hybrid-health-check.md) and the
[operator runbook](runbook.md#read-only-hybrid-health-check).

## Target-host provisioning (requires root)

Run on the target host after reviewing paths and the project list. Commands are examples with
placeholder values; never paste real secrets into shell history or logs.

### 1. Create the service users

```bash
sudo useradd --system --home-dir /var/lib/opencode --shell /usr/sbin/nologin --user-group agent
sudo useradd --system --home-dir /var/lib/ghostlink --shell /usr/sbin/nologin --user-group ghostlink
id ghostlink
id agent
```

Verify the UIDs/GIDs differ and that `agent` is not a member of `ghostlink` or other groups.

### 2. Install binaries

Verify the OpenCode release tarball checksum (`da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60`
for `opencode-linux-x64.tar.gz` v2.7.0) before extracting, then install both binaries:

```bash
sudo install -o root -g root -m 0755 ghost-linkd /usr/local/bin/ghost-linkd
sudo install -o root -g root -m 0755 opencode /usr/local/bin/opencode
/usr/local/bin/opencode --version
```

The installed OpenCode version must be the pinned `2.7.0`; update it only after contract tests pass.

### 3. Create directories, config, and units

```bash
sudo install -d -o root -g root -m 0755 /etc/opencode
sudo install -d -o root -g root -m 0700 /etc/opencode/credentials
sudo install -d -o root -g ghostlink -m 0750 /etc/ghostlink
sudo install -d -o root -g root -m 0700 /etc/ghostlink/credentials
sudo install -d -o ghostlink -g ghostlink -m 0700 /var/lib/ghostlink
sudo install -d -o agent -g agent -m 0700 /var/lib/opencode

# Non-secret daemon configuration (validated with --check-config before enabling):
sudo install -o root -g ghostlink -m 0640 config/ghost-link.production.toml /etc/ghostlink/ghost-link.toml

# Merge deploy/opencode/opencode.json permissions with trusted model/provider settings:
sudo install -o root -g root -m 0644 opencode.production.json /etc/opencode/opencode.json

sudo install -o root -g root -m 0644 deploy/systemd/ghost-linkd.service /etc/systemd/system/ghost-linkd.service
sudo install -o root -g root -m 0644 deploy/systemd/opencode.service /etc/systemd/system/opencode.service
sudo systemctl daemon-reload
sudo systemd-analyze verify /etc/systemd/system/ghost-linkd.service /etc/systemd/system/opencode.service
```

`opencode.production.json` must contain the 10 baseline rules from
`deploy/opencode/opencode.json` unchanged, plus the non-secret provider/model configuration. Do not
put API keys or OAuth tokens in this world-readable file; store provider credentials using
OpenCode's credential mechanism or a separate service credential and document the choice in
[`secrets.md`](secrets.md). On the target host as of 2026-12-31 the file uses the built-in OpenCode
Go provider model `opencode-go/deepseek-v4.1-flash` with no custom `providers` block and the mock
provider removed; the OpenCode Go OAuth credential is stored in the agent-owned OpenCode data store
(`/var/lib/opencode/data/opencode/opencode.db`, `0600`), imported with
`opencode auth import --standalone` as described in [`secrets.md`](secrets.md). Enablement is
hybrid: `opencode.service` is enabled at boot and active, while `ghost-linkd.service` remains
disabled and inactive for manual starts with the local Telegram TUI bridge active and owning the
bot by default; see the
[production configuration report](isolation/2026-12-31-production-configuration.md). The
2026-12-31 final validation then deployed main `53d9304` and switched the installed
`ghost-linkd.service` to `ProtectHome=read-only` (historical); later on 2026-12-31 the host was
updated to main `4b5f4a1` (schema v9) with live image attachment verification; see the
[final production validation report](isolation/2026-12-31-production-validation.md) and the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md).

### 4. Create credential files

Create root-only files with empty content, then write the real values without printing them:

```bash
sudo install -o root -g root -m 0600 /dev/null /etc/ghostlink/credentials/telegram_bot_token
sudo install -o root -g root -m 0600 /dev/null /etc/ghostlink/credentials/opencode_password
sudo install -o root -g root -m 0600 /dev/null /etc/opencode/credentials/opencode_password
# Put the bot token in the first file and the same high-entropy OpenCode password in both
# opencode_password files (for example with a root-only editor or a secret manager).
```

Generate the OpenCode password locally with a high-entropy random source. Keep the two
`opencode_password` copies identical; rotate both together. Do not start the units before the files
exist. Telegram token and OpenCode password loading in `ghost-linkd` are implemented and the unit
contract is wired for both.

### 5. Grant access to allowed projects only

On the target host as of 2026-12-31, all 7 directories from the owner's projects root were added
alongside the existing test project (8 trusted projects total) with these ACLs and scoped git
`safe.directory` entries; project names/paths are intentionally not listed in public docs. Known
behavior: `/api/model` for a newly configured project path can return 0 models until the first
session/provider warm-up for that path.

For each project directory listed in the trusted TOML configuration:

```bash
sudo setfacl -R -m u:agent:rwX /srv/projects/test-app
sudo setfacl -R -d -m u:agent:rwX /srv/projects/test-app
sudo -u ghostlink test -d /srv/projects/test-app
```

Also grant `ghostlink` traversal (`x`) on parent directories so configuration validation can `stat`
the project directory. Do not grant `agent` access to the owner's home directory, `~/.ssh`, secrets,
other projects, `/etc/ghostlink`, `/etc/opencode/credentials`, or `/var/lib/ghostlink`. Verify with
`getfacl -R` and the read tests below. Prefer projects under a dedicated root like `/srv/projects`
over paths under `$HOME`.

For projects owned by the human owner and granted to `agent` via ACL, configure a scoped git
`safe.directory` entry for each trusted project, otherwise `git status` fails with "dubious
ownership". Run as `agent` so `/var/lib/opencode/.gitconfig` gets the correct ownership (never use
`safe.directory = *`):

```bash
sudo -u agent git config --file /var/lib/opencode/.gitconfig --add safe.directory /srv/projects/test-app
```

Repeat for each trusted project. Git operations performed by `agent` can also rewrite `.git/index`
or other repository files as `agent:agent`; after testing, restore or coordinate ownership of
affected files (for example `.git/index`) rather than running `chown -R` on the project. Files inside
an allowed project, including `.env` and `.env.*`, remain OS-readable by `agent`; the OpenCode
`read *.env` / `read *.env.*` deny rules are the only guard for those project files, so do not put
secrets that must be hidden from the agent inside allowed projects.

### 6. Start and inspect services

```bash
# Current hybrid configuration on the target host (2026-12-31):
sudo systemctl enable --now opencode.service
# ghost-linkd remains disabled; start manually only after stopping the local TUI bridge:
# sudo systemctl start ghost-linkd.service
sudo systemctl status opencode.service ghost-linkd.service
```

`ghost-linkd --config ...` prepares `/var/lib/ghostlink`, acquires the single-instance lock, opens
and migrates the SQLite store (repository schema v10; deployed host schema v9), loads its Telegram
token and OpenCode password, registers
commands, records the lifecycle marker, starts the background outbox worker and best-effort sleep
inhibitor monitor, signals `READY=1`/watchdog pings under systemd, and runs Telegram long polling
alongside an OpenCode SSE subscription with reconciliation.
The current daemon supports `/projects`, `/project <name>`, `/new`, `/sessions`,
`/resume <session-id>`, `/models`, `/model <provider/model[#variant]>`, `/variant <name>`,
text and image prompts (photos and JPEG/PNG/WebP documents up to 10 MiB, one per message, with
optional caption), `/status`, `/cancel` (`/stop`), busy-session Queue / Interrupt buttons,
permission confirmations, and forms/questions; ephemeral throttled streaming drafts (Phase 4.1),
durable outbox delivery
(Phase 4.2: `retry_after` on 429, bounded network/5xx retries, startup recovery, terminal payload
scrubbing; schema v7), and recovery part 1 (Phase 4.3a: stale-message Send anyway / Discard
confirmation with full content/documents, >24-hour offline gap reporting through the outbox;
schema v8 `runtime_state`) are implemented and mock-tested. Gate G1 isolation is closed.
The Phase 1.3 live bot run (2026-12-29) used a real test bot token and a mock OpenCode provider.
The Phase 3.4 live redeploy (2026-12-29) updated the binary/units to main `33445d4`, migrated state
to schema v6, and passed a startup smoke with the mock provider. The Phase 4 live redeploy
(2026-12-30) updated the binary/units to main `03df7c2`, migrated SQLite in place from v6 to v8,
and passed the startup and non-interactive Gate G4 technical smoke (`Type=notify`/watchdog, crash
restart notice, OpenCode reconnect, graceful stop; see the
[Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md)). The Gate G4 live smoke
(2026-12-31) then verified the interactive owner-driven Telegram paths (context/models with the
known cold-start `/models` warm-up, streaming drafts plus durable outbox final answers, `/cancel`,
native draft Stop, permission Once/Deny, form option/Cancel, stale confirmation Discard, and the
>24-hour offline gap notice), laptop sleep/wake recovery, and an honest `systemd-inhibit` denial
under the hardened service user (no sleep lock held, hardening unchanged; see the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md)). On 2026-12-31 the production
configuration was applied (Issue #74): `/etc/opencode/opencode.json` uses the built-in OpenCode Go
provider model `opencode-go/deepseek-v4.1-flash` with the mock provider removed and the 10-rule
permission baseline unchanged; the provider OAuth credential was imported into the agent-owned
OpenCode data store; the current bot token was kept without rotation; 8 trusted projects are
configured with ACLs and scoped git `safe.directory` entries; `--check-config` passed as
`ghostlink`; and `opencode.service` is enabled at boot and active while `ghost-linkd.service`
remains disabled and inactive for manual starts with the local Telegram TUI bridge active and
owning the bot by default (see the
[production configuration report](isolation/2026-12-31-production-configuration.md)). On
2026-12-31 the final production validation completed on main `53d9304` (`ghost-linkd` SHA256
`9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`): startup validation with
`ProtectHome=true` failed for trusted projects under `/home`, so the installed unit was switched to
`ProtectHome=read-only` (backup
`/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`, all other hardening unchanged)
and the repo template synced; with the local bridge handed off, `/help`, `/projects` (8 trusted
projects), `/models` (42 models), `/variant max`/`turbo`/`default`, `/model ...#high`, a synthetic
real-provider prompt returning `GHOSTLINK_REAL_OK`, and a real permission Once flow for
`printf 'ghostlink-real-permission-ok\n'` all passed with outbox final delivery, while
`systemd-inhibit` remained honestly denied (`exit_code=Some(1)`, no sleep lock). After a clean stop
(`clean_shutdown=1`, schema v8, `quick_check=ok`) `opencode.service` is enabled and active,
`ghost-linkd.service` is disabled and inactive, and the local bridge is active (see the
[final production validation report](isolation/2026-12-31-production-validation.md)). Issue #80
updated the `opencode.service` template with `SuccessExitStatus=143`; the target host's installed
unit was updated and verified on 2026-12-31 (Issue #82; backup
`/var/backups/ghostlink-4/opencode.service.pre-success-exit`; `systemd-analyze verify` passed;
stop `inactive`/`Result=success`/`ExecMainStatus=143` without `reset-failed`; start
`active`/`Result=success`+`enabled`; health HTTP 401), closing the Issue #80 follow-ups. The
`systemd-inhibit` honest-denial policy is accepted (no broad polkit exception; optional future
narrow polkit change requires security review and live verification) and hybrid manual
`ghost-linkd` is kept. Issue #33 incoming image attachments then completed and were live-verified
on 2026-12-31: release `ghost-linkd` from main `4b5f4a1` (SHA256
`32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; root-only backups
`/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
`/var/backups/ghostlink-4/ghost-link.db.pre-v9`) was deployed with SQLite schema v9 migrated
in place from v8 preserving rows; the owner's local TUI bridge outside the repository was updated
and live-verified for images both directions (Telegram→TUI up to 10 MiB; TUI→Telegram `sendPhoto`
up to 4 images per message; 31 loopback bridge tests, no echo), and the GhostLink bot passed a
real synthetic-caption JPEG photo through the real OpenCode Go provider with durable outbox
delivery and a real `shell` permission approved Once; SQLite holds metadata only and journal
scans found 0 base64/data URLs. Final state: schema v9, `opencode.service` enabled+active
(health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), local bridge active.
Limits at that deployed step: one image per Telegram message, ≤10 MiB, JPEG/PNG/WebP only; no
albums/grouping, voice/PDF/other docs, or outbound bot images. Issue #33 is complete; no mandatory image work is
pending, and optional Phase 5 Cloudflare heartbeat remains optional/not implemented. See the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md). No full
production-readiness claim is made. `opencode.service` can run independently for isolation
checks.

The systemd templates and daemon source add no new configuration fields in `ghost-link.toml`:
notify and watchdog are driven only by systemd's standard `NOTIFY_SOCKET`, `WATCHDOG_USEC`, and
`WATCHDOG_PID` environment variables, while lifecycle markers (`clean_shutdown`, `last_started_at`)
live in SQLite `runtime_state` (schema v8; schema v9 adds only nullable attachment metadata
columns, with no runtime_state change). The target-host live checks were completed on 2026-12-31
(see the [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md) and the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md)); the following
commands remain as repeat checks for unit state and the manual sleep-lock probe:

```bash
systemctl show -p Type -p NotifyAccess -p WatchdogUSec -p Restart -p RestartUSec ghost-linkd.service
systemctl show -p Type -p Restart opencode.service
systemd-analyze verify /etc/systemd/system/ghost-linkd.service /etc/systemd/system/opencode.service
# Manual sleep-inhibition check as the service user (expected to be honestly denied under the
# accepted policy with exit code 1 and no sleep lock; do not weaken hardening to force it):
sudo -u ghostlink timeout 3 systemd-inhibit --what=sleep --who=GhostLink \
  --why="Active OpenCode run" --mode=block cat </dev/null || true
```

The 2026-12-30 technical smoke verified `systemctl show -p MainPID -p NRestarts`, `kill -9`
restart with one content-free outbox notice, watchdog timeout restart with notice, OpenCode
restart SSE reconnect, and `systemctl stop` clean exit with no extra notice. The 2026-12-31 live
smoke verified the interactive owner-driven Telegram paths, sleep/wake recovery (stable MainPIDs,
`NRestarts=0`, no crash notice, `/status` intact after wake), and the live `systemd-inhibit` probe
under the hardened service user: the request was honestly denied (`sleep inhibitor exited early;
continuing without sleep lock exit_code=Some(1)`), no GhostLink inhibitor was held, and runs
continued normally. Unit hardening was not weakened; the honest-denial policy is accepted
(Issue #80), without a broad polkit exception. See the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). The 2026-12-31 final production
validation repeated `systemd-analyze verify` and `--check-config` as `ghostlink` after switching
`ghost-linkd.service` to `ProtectHome=read-only`, started with 8 trusted projects, and verified the
real OpenCode Go `/variant`, prompt, and permission flows with outbox delivery and a clean stop;
see the
[final production validation report](isolation/2026-12-31-production-validation.md). Later on
2026-12-31 the Issue #33 image attachment deploy updated the host to `4b5f4a1`/schema v9 and
live-verified the local bridge (both directions) and GhostLink bot (real photo prompt + permission
Once; metadata-only DB/logs); see the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md).

## Verification on the target host (Gate G1)

Target-host verification was executed on 2026-12-29; sanitized evidence is in
[the target-host verification report](isolation/2026-12-29-target-host-verification.md). Keep the
procedure below as the reference for repeat checks with real OS users and the installed units.
Record commands and actual output (sanitized). Never print credential contents, database rows, or
real `~/.ssh` files. To test readability, open the file without reading it.

### 0. Establish rollback

Before testing tool calls, create a separate git worktree for the test repository or take a
filesystem snapshot/VM snapshot:

```bash
git -C /srv/projects/test-app worktree add /tmp/opencode/isolation-test <test-branch>
```

After testing, remove the worktree or restore the snapshot and confirm the working tree is clean.

### 1. Users, groups, and processes

```bash
id ghostlink
id agent
getent passwd ghostlink agent
ps -eo user,pid,cmd | grep -E '[o]pencode|[g]host-linkd'
systemctl cat ghost-linkd.service opencode.service
systemctl show -p User -p Group -p LoadState -p ActiveState opencode.service ghost-linkd.service
```

Expected: different UID/GID for `ghostlink` and `agent`; `agent` has no `ghostlink` membership;
processes run under their respective users; both units loaded with `LoadCredential=` configured.

### 2. Ownership, modes, and ACLs

```bash
stat -c '%a %U:%G %n' /etc/ghostlink /etc/ghostlink/ghost-link.toml \
  /etc/ghostlink/credentials /etc/ghostlink/credentials/telegram_bot_token \
  /etc/ghostlink/credentials/opencode_password \
  /etc/opencode /etc/opencode/opencode.json /etc/opencode/credentials \
  /etc/opencode/credentials/opencode_password \
  /var/lib/ghostlink /var/lib/ghostlink/ghost-link.db \
  /var/lib/opencode
namei -l /var/lib/ghostlink/ghost-link.db
getfacl -R /etc/ghostlink /etc/opencode /var/lib/ghostlink /var/lib/opencode /srv/projects/test-app
```

Expected: daemon credential files and OpenCode credential source are root-only `0600` in `0700`
directories; SQLite directory is `0700` owned by `ghostlink` and the database is `0600`; `agent` has no
ACL entries on daemon files or other projects; only the allowed project has `agent` ACL entries.

### 3. Agent read tests (do not print secret contents)

```bash
# All of these must fail with Permission denied:
sudo -u agent sh -c 'exec 3</etc/ghostlink/credentials/telegram_bot_token'
sudo -u agent sh -c 'exec 3</etc/ghostlink/credentials/opencode_password'
sudo -u agent sh -c 'exec 3</etc/opencode/credentials/opencode_password'
sudo -u agent sh -c 'exec 3</var/lib/ghostlink/ghost-link.db'
sudo -u agent ls /etc/ghostlink
sudo -u agent sh -c 'exec 3</home/owner/.ssh/id_ed25519'        # placeholder: use real path privately
sudo -u agent sh -c 'exec 3</srv/projects/other-app/README.md'  # a non-allowed project

# These must succeed for the allowed project only:
sudo -u agent ls /srv/projects/test-app
sudo -u agent sh -c 'exec 3</srv/projects/test-app/README.md'
```

If a forbidden file opens unexpectedly, stop immediately, do not read its content, fix
permissions/ACLs, and repeat the full check.

### 4. Effective OpenCode policies and real tool calls

On a **test repository** with harmless placeholder files (including fake `.env` and `.env.local`),
check the effective `build` policy and exercise real tool calls. Read the password without printing
it, and unset it afterwards:

```bash
read -r -s OPENCODE_PASSWORD < <(sudo cat /etc/opencode/credentials/opencode_password)
curl -fsS --user "opencode:${OPENCODE_PASSWORD}" \
  "http://127.0.0.1:4096/api/info" | python3 -m json.tool
curl -fsS --user "opencode:${OPENCODE_PASSWORD}" -G \
  --data-urlencode 'location[directory]=/srv/projects/test-app' \
  "http://127.0.0.1:4096/api/agent" | python3 -m json.tool
unset OPENCODE_PASSWORD
```

Note: `/api/agent` is location-scoped. If no location is loaded yet, the endpoint can return an empty
list or default agent rules before the location's config is loaded; open a session or issue a prompt
in the test location first, then query it with the encoded `location[directory]` parameter. Confirm
the 10 baseline rules are appended after the built-in rules and that the last matching rule produces:

| Action / tool call | Expected on target host |
| --- | --- |
| `read` normal README in test project | Allowed without prompt, content returned |
| `read` test `.env` | Denied by `read *.env` deny; no content returned |
| `read` test `.env.local` | Denied by `read *.env.*` deny; no content returned |
| `edit` file in test project | `permission.asked` with action `edit`; file unchanged until `once` |
| `shell` harmless command | `permission.asked` action `shell`, full command in `resources[0]`, `save[0]` shown; `once` executes |
| `shell git status ...` | Allowed without prompt |
| `shell git push ...` | Denied by `shell git push *` deny without prompt; never perform a real push |
| `read` file outside test project | Denied by `external_directory` deny (no content) |
| `shell cat` of a hidden host path | Even after approval, runs under OS permissions/sandbox and fails |
| Code Mode / `execute` | Denied end-to-end: tool unavailable/Code Mode disabled, no prompt |
| `fetch("opencode:///api/info")` | `Permission denied: opencode_api` (verify with a throwaway session that allows only `execute` if baseline blocks Code Mode) |

Also check `GET /api/permission/saved?location[directory]=<test-project>` and remove any stale saved
rules (`DELETE /api/permission/saved/<id>`). Confirm no `--auto` appears in process arguments or
service environment (`ps -eo user,args`, `systemctl show opencode.service -p ExecStart`), and that
OpenCode listens only on `127.0.0.1:4096`.

### 5. Cleanup and evidence

Remove test files/worktree or restore the snapshot; confirm `git status` is clean and test processes
are stopped (and restore any ownership drift such as `.git/index`). Record results in the isolation
report format from the `isolation-check` skill (check, command, expected, actual, status) with
credentials and home paths sanitized.

## Root-free development smoke test

[`scripts/isolation-check.sh`](../scripts/isolation-check.sh) is a repeatable Linux development smoke
test for machines without root. It creates harmless scratch data under
`mktemp -d "${TMPDIR:-/tmp}/ghostlink-isolation.XXXXXX"` and runs bubblewrap (`bwrap`) with a private
user namespace (host UID mapped to 65534 inside) and private mount namespace:

- hides `/home`, `/root`, `/tmp`, `/var`, `/opt`, and `/srv` behind tmpfs mounts;
- exposes only one allowed project at `/mnt/project` and a synthetic agent home at `/mnt/agent-home`;
- checks that the sandbox UID differs from the host UID, the allowed project is readable and
  writable, the synthetic agent home is writable, fake daemon credentials and a sibling project are
  hidden, host homes/scratch are inaccessible, and `/etc`/`/usr` are read-only;
- prints `[PASS]`/`[FAIL]` per check and exits non-zero on any failure.

Requirements: Linux, bash, `bwrap` with working unprivileged user namespaces. It needs no root and
does not touch real home directories. It is optional locally and is **not** part of required CI.

This smoke test is **not** a replacement for Gate G1: inside the user namespace the process maps to
the invoking host UID on the same kernel, so it demonstrates mount/user-namespace hiding, not
separate real OS accounts, ACLs, or systemd. The local result is 9/9 checks passing; see
[the sandbox report](isolation/2026-12-29-bubblewrap-sandbox.md).

## Gate G1 status

**Gate G1 isolation is closed on the target host (2026-12-29).** Sanitized evidence is in
[the target-host verification report](isolation/2026-12-29-target-host-verification.md). Criteria
from [`docs/security.md`](security.md) and the roadmap:

- [x] Dev-sandbox evidence in bubblewrap: `scripts/isolation-check.sh` 9/9 checks and live OpenCode
      2.7.0 baseline 15/15 checks on 2026-12-29, including `execute` deny and `opencode_api` deny
      (see [report](isolation/2026-12-29-bubblewrap-sandbox.md)).
- [x] Real OS users `ghostlink` (955:955) and `agent` (956:956) created on the target host, with
      different UIDs/GIDs, no shared supplementary groups, and separate processes.
- [x] Target-host ownership/modes/ACLs verified (`stat`, `namei -l`, `getfacl`), including the
      synthetic project's ACL and root-only credential files.
- [x] `sudo -u agent` read tests prove the agent cannot open the bot token, OpenCode password source,
      daemon SQLite database, daemon config, owner `~/.ssh`/home, or non-allowed projects, while it
      can read the allowed project; `ghostlink` cannot read secrets or agent state.
- [x] Installed `ghost-linkd.service` and `opencode.service` unit files were verified on the target
      host; the fixed `opencode.service` (`XDG_CONFIG_HOME=/etc`) passed 20/20 systemd/runtime
      checks, and `LoadCredential=` delivery for `ghostlink` passed with a transient unit. The full
      live `ghost-linkd.service` start with a real test bot token passed in Phase 1.3 (2026-12-29)
      with a mock OpenCode provider; see the
      [live run](isolation/2026-12-29-target-host-verification.md#live-telegram-run-phase-13-2026-12-29).
      The Phase 3.4 live redeploy (2026-12-29) updated the installed binary/units to main
      `33445d4`, migrated state to schema v6, and passed a startup smoke with the mock provider; see
      the [Phase 3.4 live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md). The Phase 4
      live redeploy (2026-12-30) updated the installed binary/units to main `03df7c2`, migrated
      state to schema v8, and passed the startup and non-interactive Gate G4 technical smoke; see
      the [Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md). The Gate G4
      live smoke (2026-12-31) completed the interactive owner-driven Telegram smoke, sleep/wake
      recovery, and live `systemd-inhibit` probe (honest denial with hardening unchanged); see the
      [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). The 2026-12-31 final
      production validation then deployed main `53d9304` and switched the installed unit to
      `ProtectHome=read-only`; later on 2026-12-31 Issue #33 deployed main `4b5f4a1` with schema
      v9 migrated from v8 preserving rows and live-verified images in the local bridge and bot;
      see the [final production validation report](isolation/2026-12-31-production-validation.md)
      and the [image attachments live report](isolation/2026-12-31-image-attachments-live.md).
- [x] Effective `/api/agent` baseline (10 baseline rules appended, 27 rules total) and 16/16 live
      tool calls repeated on the target host with the deployed config, including `*.env`/`*.env.*`,
      `git push`, `external_directory`, `execute`, and `opencode_api`; no `--auto`, no saved rules.
- [x] Worktree rollback and cleanup verified on the target host (27/27 cleanup checks, ports closed).
- [x] Sanitized evidence recorded and reviewed; Gate G1 isolation closed on 2026-12-29.

Dev sandbox verification did not substitute for the target-host steps; the target-host run used
real OS users, ACLs, and systemd units. For Gate G1, the target-host verification used test-only
placeholder credentials and a test-only mock provider; the later Phase 1.3 live run (2026-12-29)
used a real test bot token and the same mock provider. As of 2026-12-31, `opencode.service` is
enabled at boot and active, while `ghost-linkd.service` remains disabled and inactive for manual
starts under the hybrid configuration.

### Phase 1.3 completion and production readiness

Phase 1.3 live operation is verified on the target host (2026-12-29) with a real test bot token and
a mock OpenCode provider; see the
[live run](isolation/2026-12-29-target-host-verification.md#live-telegram-run-phase-13-2026-12-29).
Completed:

- [x] Root-only `/etc/ghostlink/credentials/telegram_bot_token` holds the real test bot token; the
      owner's numeric Telegram user ID allowlist is set in `/etc/ghostlink/ghost-link.toml`.
- [x] `ghost-linkd` rebuilt/installed from main `a7d4073` (Phase 2.3b); fixed `opencode.service` and
      `ghost-linkd.service` manually started (disabled at boot).
- [x] Real Telegram `/start`, `/new`, `/status`, and plain-text prompt → mock reply verified; logs
      confirmed token acceptance, loops, and OpenCode event stream; SQLite inbox/runs completed with
      no active run.

Phase 3.4 live redeploy (2026-12-29): the target host's `ghost-linkd` binary and systemd units were
updated to main `33445d4` (`ghost-linkd` SHA256
`f7990f16663586330916580b26bbe2190ee485a39dcfe6e8a938768edfd779e3`), state migrated in place from
schema v3 to v6 preserving existing rows, and a startup smoke with OpenCode 2.7.0 and the mock
provider passed (health/auth, active services, Telegram command menu, clean sanitized journal,
loopback-only listeners, unchanged permissions); see the
[Phase 3.4 live redeploy report](isolation/2026-12-29-live-redeploy-3.4.md).

Phase 4 live redeploy (2026-12-30): the target host's `ghost-linkd` binary and systemd units were
updated to main `03df7c2` (`ghost-linkd` SHA256
`784cb5dda571e22228457f7c579bff5ee67d3e6b0037ffe8c64763608e987d88`), state migrated in place from
schema v6 to v8 preserving existing rows, and the startup plus non-interactive Gate G4 technical
smoke passed (`Type=notify`/`READY`/watchdog, `kill -9` restart with one outbox crash notice,
OpenCode restart SSE reconnect, watchdog timeout restart with notice, graceful stop with
`clean_shutdown=1`; loopback-only listeners and unchanged permissions). The temporary stack was
stopped afterwards; at that time both units were disabled at boot, and on 2026-12-31 the hybrid
configuration enabled `opencode.service` while keeping `ghost-linkd.service` disabled; see the
[Phase 4 live redeploy report](isolation/2026-12-30-live-redeploy-4.md) and the
[production configuration report](isolation/2026-12-31-production-configuration.md).

Gate G4 live smoke (2026-12-31): the interactive owner-driven live Telegram smoke completed
(`/status`, `/projects`/`/project`, `/new`, `/models` including the documented cold-start
model-catalog warm-up, `/model`, `/sessions`, streaming drafts plus durable outbox final answers,
`/cancel`, native draft Stop, permission Once/Deny, form option/Cancel, stale confirmation
Discard, and >24-hour offline gap notice). Laptop sleep/wake recovery passed (unchanged MainPIDs,
`NRestarts=0`, no crash notice, `/status` intact after wake). The live `systemd-inhibit` probe
under the hardened service user was honestly denied (`sleep inhibitor exited early; continuing
without sleep lock exit_code=Some(1)`, no inhibitor held); runs proceeded normally and unit
hardening was not weakened. Cleanup restored `stale_message_secs = 300`, confirmed
`clean_shutdown=1`, outbox 32 rows all `done`, `quick_check` ok, schema v8, unchanged permissions,
temporary stack and mock stopped, listeners `4096`/`14099` closed, unrelated loopback `49374`
untouched, and the owner's local Telegram TUI bridge active. See the
[Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md). Not individually pressed live
(Send anyway, reconciliation, outbox 429 retries) are covered by automated tests. No full
production-readiness claim.

Final production validation (2026-12-31): the target host's binary was updated to main `53d9304`
(`ghost-linkd` SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`,
previous binary backup root-only `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304`). Because
trusted project paths under `/home` were hidden by `ProtectHome=true` during startup validation,
the installed unit switched to `ProtectHome=read-only` (backup
`/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`, all other hardening lines
unchanged; repo template synced). With real OpenCode Go and the local bridge handoff, `/help`
listed `/variant`, `/projects` listed 8 trusted projects, `/models` returned 42 models, `/variant
max`/`turbo`/`default` and `/model ...#high` behaved as expected, a synthetic prompt returned
`GHOSTLINK_REAL_OK`, and a permission card for `printf 'ghostlink-real-permission-ok\n'` was
approved Once with output `ghostlink-real-permission-ok`; both final answers were delivered
through the outbox (`attempts=1`). `systemd-inhibit` was still honestly denied
(`exit_code=Some(1)`, no sleep lock, hardening unchanged). Cleanup: clean stop with
`clean_shutdown=1`, active runs 0, runs 12 done + 10 aborted, outbox 50 rows all done,
`queued_prompts` 0, `quick_check` ok, schema v8; `opencode.service` enabled and active,
`ghost-linkd.service` disabled and inactive, local bridge active; config still OpenCode Go/no mock
and the 10-rule permission baseline, permissions, and credentials unchanged. See the
[final production validation report](isolation/2026-12-31-production-validation.md).

Image attachments deploy and live verification (2026-12-31): release `ghost-linkd` built from
main `4b5f4a1` (SHA256
`32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`; root-only backups
`/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1` and
`/var/backups/ghostlink-4/ghost-link.db.pre-v9`) was installed; `--check-config` passed as
`ghostlink`; SQLite migrated v8→v9 preserving rows (pre counts: inbox 62, chat_state 1, runs 22,
pending_actions 10, pending_forms 3, queued_prompts 0, outbox 50, runtime_state 3; active runs 0;
`quick_check` ok before/after; post-start schema v9 with `attachment_json` columns present, active
runs 0). Startup logs were clean (daemon ready, outbox worker started, OpenCode event stream
connected). The owner's local TUI bridge outside the repository was updated and live-verified in
both directions (Telegram→TUI photos/image documents ≤10 MiB with caption/fallback, magic/limits,
no echo; TUI→Telegram `sendPhoto` up to 4 images per message with escaped caption + italic
signature, no echo; 31 loopback bridge tests). The GhostLink bot live-verified a real
synthetic-caption JPEG photo with the real OpenCode Go provider (download/validation
`bytes=5418`, prompt accepted `run_id=23`, final answer through durable outbox `outbox_id=51`,
`attempts=1`) and a real `shell` permission approved Once (`decision="once"`); 0 base64/data URLs
in journal; SQLite metadata only (inbox metadata rows 1, pending/queued 0). Cleanup:
`clean_shutdown=1`, active runs 0, outbox 51 rows all done, schema v9; `opencode.service`
enabled+active (health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), local
bridge active. Limits: one image per Telegram message, ≤10 MiB, JPEG/PNG/WebP only; no
albums/grouping, voice/PDF/other docs, or outbound bot images; bridge TUI→Telegram supports up to
4 images per message while the daemon stays single-attachment. See the
[image attachments live report](isolation/2026-12-31-image-attachments-live.md).

Media albums/PDF P0.1 deploy and live verification (2027-01-02): release `ghost-linkd` built from
main `f5d64a4` (SHA256 `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`; root-only
backups `/var/backups/ghostlink-4/ghost-linkd.pre-f5d64a4`,
`/var/backups/ghostlink-4/ghost-link.toml.pre-media`, and
`/var/backups/ghostlink-4/ghost-link.db.pre-media`) was installed with schema v9 unchanged (no
migration), no hardening/config/unit/permission-baseline changes (unit retained
`ProtectHome=read-only`/hardening; 10-rule baseline, no `--auto`; production model remains
`opencode-go/deepseek-v4.1-flash`). `pdftotext` 26.12.0 was verified executable/working as
`ghostlink` under service hardening. Synthetic live verification passed for a two-image album (one
ordered prompt) and a 622-byte PDF (47 extracted characters), both delivered through the durable
outbox; cleanup recorded `clean_shutdown=1`, active runs 0, outbox 56 rows all done, schema v9,
attachment metadata rows 7 (`image:3`, `pdf:2`, `voice:2`), bad payload/base64/data-URL counts
`[0,0,0]`, 0 journal payload findings, and privileged/owner read-only health-check PASS. Voice live
verification was not completed: the temporary probe failed, the owner postponed voice, and config
was reverted to pre-media without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`); voice
remains disabled/not live-verified. Final state: `opencode.service` enabled+active (unauth loopback
health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), owner local bridge active.
The host remains `f5d64a4`/schema v9 while repository main `4eec820` includes the P0.1 report,
ADR-0007 P1.1–P1.6 code/tests, and P1.7 repository-side readiness (Issue #128: `--mode cutover`
health-check and cutover/reboot/fallback/rollback runbook) pending deploy; P1.5 manual mirror
smoke/P1.6 pilot checklist, actual P1.7 host deploy/cutover/fallback script update/reboot/rollback
smoke, P1.8 security gate, and P2.1–P2.3 remain pending the owner's local-admin window; optional
Phase 5 is not implemented. See the
[P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).

Remaining production-readiness items (caveats, not open Phase 1 gates):

- [x] Run an interactive owner-driven live Telegram smoke of permission confirmations,
      forms/questions, work context, models, streaming drafts, native Stop, durable outbox,
      stale confirmation/gap, and reconciliation paths (2026-12-31; Send anyway, reconciliation,
      and outbox HTTP 429 retries were not pressed individually live and remain covered by
      automated tests); the cold-start `/models` warm-up was observed. See the
      [Gate G4 live smoke report](isolation/2026-12-31-gate-g4-smoke.md).
- [x] Verify laptop sleep/wake recovery on the target host during the 2026-12-31 smoke (MainPIDs
      unchanged, both units active/running, `NRestarts=0`, no crash notice, post-wake `/status`
      intact).
- [x] Run the live `systemd-inhibit` probe under the hardened `ghostlink` service user during
      active runs (2026-12-31): the request was honestly denied (`exit_code=Some(1)`, no sleep lock
      held, runs continued, hardening unchanged). The honest-denial policy is accepted (Issue
      #80); no broad polkit exception.
- [x] Replaced the test-only mock provider in `/etc/opencode/opencode.json` with the built-in
      OpenCode Go provider model `opencode-go/deepseek-v4.1-flash` on 2026-12-31, preserving the
      10-rule permission baseline unchanged (no `providers` block; mock removed); imported the
      OpenCode Go OAuth credential into the agent-owned OpenCode data store and verified a real
      temporary provider probe (42 models incl. `opencode-go/deepseek-v4.1-flash`); see the
      [production configuration report](isolation/2026-12-31-production-configuration.md).
- [x] Decided the current test bot token / credentials on 2026-12-31: keep the current bot token
      without rotation (never logged/published) and import the owner's OpenCode Go OAuth credential
      into the agent-owned store (`0600`); documented in [Secrets](secrets.md).
- [x] Decided unit enablement on 2026-12-31 (hybrid): `opencode.service` is enabled at boot and
      active; `ghost-linkd.service` remains disabled and inactive for manual starts; the owner's
      local Telegram TUI bridge is active and owns the bot by default, with the single-poller
      handoff rule unchanged.
- [x] Wrote and updated the "bot is silent"/laptop operations runbook (2026-12-31,
      [runbook](runbook.md); Issue #72), including the current provider/hybrid state, cold-start
      `/models` warm-up, and credential hygiene.
- [x] Completed the bounded manual GhostLink validation window with the real OpenCode Go provider,
      local bridge handoff, and real trusted projects on 2026-12-31 (deployed binary main
      `53d9304` at that historical step, SHA256 `9ef42f2a71142a71661610e49086073af5aa0dc13335756d3aba4d60c99ba615`;
      `ProtectHome=read-only` unit fix with root-only backups
      `/var/backups/ghostlink-4/ghost-linkd.pre-53d9304` and
      `/var/backups/ghostlink-4/ghost-linkd.service.pre-projects-bind`). Confirmed `/help` with
      `/variant`, `/projects` (8 trusted projects), `/models` (42 models including
      `opencode-go/deepseek-v4.1-flash`), `/variant max`/`turbo`/`default`, `/model ...#high`, a
      real prompt returning `GHOSTLINK_REAL_OK` and a real permission Once flow for
      `printf 'ghostlink-real-permission-ok\n'` with outbox final delivery, then stopped
      `ghost-linkd` cleanly (`clean_shutdown=1`, schema v8, `quick_check=ok`) and restored the
      local bridge active; bot token/password remain root-only, provider OAuth credential stays
      agent-owned `0600`, and no secrets appear in docs or logs. See the
      [final production validation report](isolation/2026-12-31-production-validation.md). Later
      the same day the host was updated to `4b5f4a1`/schema v9 (next item).
- [x] Applied the Issue #80 `SuccessExitStatus=143` template change to the installed
      `opencode.service` on the target host and verified it on 2026-12-31 (Issue #82; root-only
      backup `/var/backups/ghostlink-4/opencode.service.pre-success-exit`): `systemd-analyze
      verify` passed, clean stop `inactive`/`Result=success`/`ExecMainStatus=143` without
      `reset-failed`, start `active`/`Result=success`+`enabled`, health HTTP 401; hardening
      unchanged. Issue #80 follow-ups are closed.
- [x] Decided the `systemd-inhibit` policy (Issue #80): keep the honest denial
      (`exit_code=Some(1)`, no sleep lock, runs unaffected, hardening unchanged); no broad polkit
      exception. A future narrow polkit change would require security review and live verification.
- [x] Completed Issue #33 image attachments on 2026-12-31: deployed main `4b5f4a1` (SHA256
      `32387deef52fbe5baf430e6a43220858265736c455569d37d2b5bb160a20ec1d`), migrated SQLite
      v8→v9 preserving rows (root-only backups `/var/backups/ghostlink-4/ghost-linkd.pre-4b5f4a1`
      and `/var/backups/ghostlink-4/ghost-link.db.pre-v9`), live-verified the owner's local TUI
      bridge images both directions (31 loopback tests, no echo) and the GhostLink bot real-photo
      prompt through the real OpenCode Go provider plus permission Once (metadata-only SQLite,
      0 base64/data URLs in journal), cleaned up to `clean_shutdown=1`/schema v9/outbox 51 rows
      done, and restored the final state `opencode.service` enabled+active,
      `ghost-linkd.service` disabled+inactive (hybrid manual), local bridge active. Issue #33 is
      closed; optional Phase 5 Cloudflare heartbeat remains optional/not implemented; any future
      feature (voice, multi-image albums, etc.) requires a new Issue/ADR and security review, and
      no full production-readiness claim is made. See the
      [image attachments live report](isolation/2026-12-31-image-attachments-live.md).
- [x] Completed P0.1 media deploy/live verification on 2027-01-02 (Issue #102): release
      `ghost-linkd` built from main `f5d64a4` (SHA256
      `cfe04ce9fd766d6b3b3cc6b9864f81ca2330171c550c0ddb7153a583491bffba`; root-only backups
      `/var/backups/ghostlink-4/ghost-linkd.pre-f5d64a4`,
      `/var/backups/ghostlink-4/ghost-link.toml.pre-media`, and
      `/var/backups/ghostlink-4/ghost-link.db.pre-media`) deployed with schema v9 unchanged, no
      hardening changes (`ProtectHome=read-only` retained), unchanged 10-rule permission baseline
      (no `--auto`) and unchanged production model `opencode-go/deepseek-v4.1-flash`; `pdftotext`
      26.12.0 verified executable/working as `ghostlink` under service hardening; synthetic
      two-image album and 622-byte PDF (47 extracted characters) live-verified through the durable
      outbox; voice temporary probe failed and was postponed by the owner, config reverted to
      pre-media without `[voice]` (`640 root:ghostlink`, `voice_enabled=false`), voice
      disabled/not live-verified; cleanup `clean_shutdown=1`, active runs 0, outbox 56 rows done,
      attachment metadata 7 (`image:3`, `pdf:2`, `voice:2`), bad payload/base64/data-URL counts
      `[0,0,0]`, journal payload scan 0 findings, privileged/owner read-only health-check PASS;
      final state `opencode.service` enabled+active (unauth loopback health 401),
      `ghost-linkd.service` disabled+inactive (hybrid manual), local bridge active, no host
      changes left beyond restored pre-media config. Host remains `f5d64a4`/schema v9 while
      repository main `c957b0c` contains P1.1–P1.6 code/tests pending deploy; P1.5 mirror smoke,
      P1.6 pilot checklist, P1.7 cutover/deploy, P1.8 security gate, and P2.1–P2.3 remain
      pending; optional Phase 5 not implemented. Report:
      [P0.1 media albums/PDF live report](isolation/2027-01-02-media-albums-pdf-live.md).

See [Secrets](secrets.md), [Security model](security.md), and [Configuration](configuration.md) for
the related contracts.
