# ADR-0004: Direct OpenCode V2 HTTP API backend (D2)

- **Status:** Accepted
- **Date:** 2026-12-29
- **Deciders:** Yuriy Tretyakov (`@code-warlord-dev`)
- **Related:** [#5](https://github.com/code-warlord-dev/ghost-link/issues/5),
  [ADR-0002](0002-toolchain-and-dependency-policy.md),
  [ADR-0003](0003-build-custom-rust-daemon.md),
  [ADR-0005](0005-telegram-long-polling-transport.md), [Architecture](../architecture.md),
  [Security model](../security.md#6-opencode-permission-baseline)

## Context

D2 asked how the daemon talks to the agent backend: directly to the local OpenCode server API or
through Open WebUI. The development plan recommended the direct API and kept Open WebUI as an option
only if browser chat or history is required. Facts verified on 2026-12-29:

- **OpenCode v2.7.0** is the latest release (2026-12-29), MIT licensed:
  [docs](https://opencode.ai/docs/), [API reference](https://opencode.ai/docs/build/api),
  [OpenAPI](https://opencode.ai/docs/openapi.json).
- **Server and auth.** `opencode serve --hostname 127.0.0.1 --port 4096` exposes the server. HTTP
  Basic auth always uses username `opencode`; the password comes from `OPENCODE_PASSWORD`
  (`OPENCODE_SERVER_PASSWORD` is a legacy alias). `GET /api/info` returns JSON
  `ServerInfo {version, pid, urls, paths, capabilities}`; bad auth returns 401. A health check must
  validate the JSON body, not just an HTTP 200, because old paths may return HTML with HTTP 200.
- **API stability.** The API is labeled **Experimental** (`info.version` 0.0.1), and breaking changes
  occurred in v2.6.0 and v2.7.0. The OpenAPI document has no `securitySchemes` or `servers` and is not
  sufficient for client generation.
- **Endpoints.**
  - `POST /api/session` with a client `id` (`ses...`, idempotent), `location.directory`, and
    title/agent/model/permissions.
  - `POST /api/session/{id}/prompt` with `text` and an optional client `id` (`msg...`, idempotent,
    409 on mismatched session/type), `delivery: "steer" | "queue"` (default `steer`), and `resume`
    (default `true`). It returns an inbox item immediately, not the final answer.
  - `GET /api/event` is an SSE stream: volatile, with a 4096-event queue, disconnect of slow
    consumers, no replay, and a 15 s heartbeat. An experimental durable log is available at
    `GET /api/experimental/session/{id}/log?after=<seq>&follow=true`.
  - Permissions list and `POST /api/session/{id}/permission/{requestID}/reply` with
    `{decision: "once" | "always" | "reject"}`. `reject` rejects all pending permissions of the
    session; `always` saves durable project-scoped rules. Saved-rules endpoints exist.
  - Forms: `POST /api/session/{id}/form/{formID}/reply` and delete. Interrupt:
    `POST /api/session/{id}/interrupt?resume=false`. Inbox deletion is available.
  - Read endpoints use singular names (`/api/model`, `/api/model/default`, `/api/provider`,
    `/api/agent`, `/api/project`, `/api/session`, `/api/session/active`,
    `/api/session/{id}/message`) with a `location[directory]` query parameter.
- **No official Rust client.** The official client is TypeScript (`@opencode/client` 2.7.0). The Rust
  crate `opencode-ai` 0.1.1 targets model providers, not the server; unofficial crates target V1.
- **ACP exists.** `opencode acp` speaks JSON-RPC over stdio and supports permissions, forms, and
  cancel. It is not the chosen integration path.
- **Security follow-up for 2.7.0.** OpenCode 2.7.0 adds Code Mode `execute` and the `opencode_api`
  permission, which lets an agent call `fetch("opencode:///api/...")`. The default base policy allows
  `*`, and `external_directory` defaults to allow in V2. The Phase 0.2 spike must test whether the
  agent can self-approve permissions through `opencode_api` or `execute` and confirm explicit
  `deny`/`ask` rules. Do not deploy against 2.7.0+ until this is verified.
- **Auto-resume on restart.** OpenCode itself auto-resumes sessions with an unclosed write-ahead
  claim on restart. That is not exactly-once execution; the bot must reconcile and report the real
  state instead of assuming no run.

## Decision

1. **D2 accepted: direct OpenCode V2 HTTP API.** GhostLink talks directly to the local OpenCode
   server HTTP API. Open WebUI is excluded from the architecture and is not a dependency.
2. **Pin OpenCode 2.7.0 for Phase 0.2–1.x.** Bump the pinned version only after the contract tests
   and sanitized fixtures are updated in the same change. Record the pinned version in fixtures and
   docs.
3. **Thin own Rust adapter.** Build a manual typed client in Rust with `reqwest`, `serde`, and SSE,
   protected by contract tests from sanitized fixtures. Do not generate a client from the incomplete
   OpenAPI document and do not depend on unofficial V1 crates.
4. **Loopback and Basic auth only.** The server binds `127.0.0.1`; the daemon authenticates as
   username `opencode` with a password delivered as a systemd credential (`OPENCODE_PASSWORD`). The
   health check calls `GET /api/info` and validates the JSON body (including version and
   capabilities), not merely HTTP 200.
5. **Idempotent, non-replaying delivery.** Use client `id` values for sessions (`ses...`) and
   prompts (`msg...`). A prompt returns an inbox item, not the final answer; outcome is tracked from
   events and read endpoints. Never replay a prompt automatically after an uncertain dispatch. Account
   for the defaults `delivery: "steer"` and `resume: true` and use `steer`/`queue` explicitly where
   the UI offers Queue or Interrupt and send. Use `resume=false` with interrupt for `/cancel`.
6. **Permission and form semantics.** Map Once/Always/Deny explicitly: `always` shows the exact rule
   that will be saved because it creates durable project-scoped rules; `reject` rejects all pending
   permissions of the session, so the UI and state machine must handle that wider effect. Forms are
   answered through the form reply endpoint. Document unknown event types without crashing.
7. **Volatile events plus reconciliation.** Treat `/api/event` as lossy: reconnect with backoff and
   jitter, and reconcile through read endpoints and the experimental durable log
   (`GET /api/experimental/session/{id}/log?after=<seq>&follow=true`). After an OpenCode restart,
   reconcile and report the real state, including sessions OpenCode auto-resumed.
8. **Permission verification gate.** Before any deployment on OpenCode 2.7.0+, Phase 0.2 must verify
   `execute` (Code Mode), `opencode_api`, and explicit `external_directory` deny/ask rules. The
   permission baseline in [Security model](../security.md#6-opencode-permission-baseline) is not
   deployable for 2.7.0+ until verified. No unverified rules are recorded in advance.
9. **ACP is a fallback only.** `opencode acp` remains a documented fallback if the HTTP API proves
   too unstable. Switching to it requires a new ADR.

## Alternatives considered

| Alternative | Why not chosen |
| --- | --- |
| Open WebUI between the daemon and OpenCode | Adds a second service and its own auth and internal API/WebSocket surface for a browser UI GhostLink does not need; direct HTTP V2 is the supported server contract. |
| Official TypeScript `@opencode/client` in a Node sidecar | Adds a Node runtime and another process beside the Rust daemon (ADR-0002) just to wrap HTTP calls; a thin Rust adapter over the endpoints is smaller and keeps one language. |
| Unofficial Rust crates (`opencode-ai` 0.1.1 or V1 crates) | `opencode-ai` targets model providers, not the server; unofficial crates target the V1 API and lack the V2 endpoints and auth model. |
| Generate a client from the OpenAPI document | The API is experimental (v2.6.0/v2.7.0 breaking changes), and the OpenAPI document lacks `securitySchemes` and `servers`; generated code would be incomplete. |
| ACP (`opencode acp`) JSON-RPC over stdio | Exists and supports permissions, forms, and cancel, but the owner chose the HTTP V2 API to avoid a second integration path and stdio subprocess coupling; retained only as a fallback that needs a new ADR. |

## Consequences

### Positive

- One local HTTP integration over loopback with Basic auth; no extra web service, browser stack, or
  Node sidecar.
- A thin Rust adapter keeps the dependency surface small, and the pinned 2.7.0 plus fixtures make
  breaking upstream changes visible in contract tests.
- Idempotency keys, SSE, the durable log, and API reconciliation align with the no-replay and
  one-active-run invariants.

### Negative

- The API is Experimental; v2.6.0 and v2.7.0 already broke compatibility, so version bumps require
  fixture and test updates.
- SSE is volatile: slow consumers are disconnected after the 4096-event queue fills and there is no
  replay; the experimental durable log may itself change.
- GhostLink owns its client and fixtures, and must handle awkward semantics (`reject` clears all
  pending session permissions, `always` writes durable project rules, prompt defaults are
  `steer`/`resume`).
- OpenCode 2.7.0 permission defaults and Code Mode may allow self-approval until explicit rules are
  verified, blocking deployment until Phase 0.2 finishes.
- OpenCode auto-resumes sessions with an unclosed write-ahead claim on restart, so the bot must
  reconcile and report the real state.

### Follow-up

- Phase 0.2 spike on OpenCode 2.7.0: auth and JSON `info`; session/prompt idempotency with client
  ids and `delivery`/`resume`; SSE disconnect/reconnect and durable log; permission `once`/`always`/
  `reject`; `execute`/`opencode_api` self-approval check; forms; interrupt; server restart and
  reconciliation; sanitized fixtures in `docs/spikes/` and a written report.
- Update the permission baseline in `docs/security.md` only after verification; use a new or
  amended ADR if a decision changes.
- Phase 2.2 and Phase 6.1: contract tests from sanitized fixtures; bump OpenCode only together with
  updated fixtures and tests.

## References

- [OpenCode v2.7.0 release](https://github.com/anomalyco/opencode/releases/tag/v2.7.0)
- [OpenCode documentation](https://opencode.ai/docs/)
- [OpenCode API reference](https://opencode.ai/docs/build/api)
- [OpenCode OpenAPI document](https://opencode.ai/docs/openapi.json)
- [ADR-0002: Toolchain and dependency freshness policy (D4)](0002-toolchain-and-dependency-policy.md)
- [ADR-0003: Build a custom Rust daemon (D1)](0003-build-custom-rust-daemon.md)
- [ADR-0005: Outbound-only Telegram long polling (D3)](0005-telegram-long-polling-transport.md)
- [API spikes](../spikes/README.md) and the `api-spike` skill
- [Development plan](<../Telegram-пульт для локального AI-агента план разработки.md>)

## Addendum (2026-12-29): Phase 0.2 verification

An isolated live spike on OpenCode v2.7.0 (official Linux x64 binary, SHA256
`da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60`, local mock provider only, no
real credentials or projects) verified auth and JSON `/api/info`, session/prompt idempotency
(including 409 conflict), SSE volatility and no replay, default `serve` experimental log no-replay
(`events.persist=false`), permission `once`/`always`/`reject` semantics (including session-wide
`reject`), `opencode_api` `allow`/`ask`/`deny` and no self-approval through `opencode://`,
`external_directory` for file tools plus the shell caveat, forms, interrupt, and foreground
`opencode serve` not auto-resuming after `SIGKILL`.

The permission baseline in [`docs/security.md`](../security.md#6-opencode-permission-baseline) was
updated with the live-verified `opencode_api` rules (plus `external_directory` and `reject` notes)
and an `execute` deny rule based on the documented action-gate semantics and default behavior; the
end-to-end `execute` deny check remains tracked below. Report and fixtures:
[spike report](../spikes/2026-12-29-opencode-v2.7.0-api/README.md).

Remaining to verify: `execute` deny end-to-end and `--service` auto-resume (Phase 1.2/1.3), plus the
items listed as unverified in the spike report.
