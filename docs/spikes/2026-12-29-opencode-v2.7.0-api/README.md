# OpenCode 2.7.0 API spike (Phase 0.2)

- **Date:** 2026-12-29
- **Status:** Completed
- **Question:** Which OpenCode 2.7.0 HTTP API, SSE, permission, Code Mode, form, interrupt, and
  restart behaviors must the GhostLink adapter and security baseline rely on, and can the Phase 0.2
  permission baseline be deployed on 2.7.0?
- **Tested binary:** `opencode` v2.7.0 from the official Linux x64 release, SHA256
  `da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60`.
- **Environment:** isolated temporary directories with `env -i` and separate XDG dirs; OpenCode on
  `127.0.0.1:14096` and a local mock OpenAI-compatible provider on `127.0.0.1:14097`. No real
  credentials, projects, or Telegram calls were used. The pre-existing working CLI and state were
  left untouched; the isolated 2.7.0 binary was used.
- **Fixtures:** [`fixtures/`](fixtures/) — 36 sanitized files (34 JSON, 1 SSE, 1 JSONL). Host paths
  are replaced with `/home/test/...`, identifiers are stabilized, and credentials/tokens are
  removed.
- **Conclusion:** Gate G0 API evidence is complete. The 2.7.0 permission behavior is verified for
  the updated baseline in [`docs/security.md`](../../security.md#6-opencode-permission-baseline):
  health must validate JSON, SSE is volatile, default `serve` does not replay or auto-resume, and
  `opencode_api`/`execute`/`external_directory` need explicit rules. Remaining unverified items are
  listed in [§12](#12-verified-vs-unverified).

In the commands below, `OPENCODE_TEST_AUTH`, `OPENCODE_WRONG_AUTH`, and `OPENCODE_TEST_PASSWORD`
are test-only values kept in the shell and never committed. `OPENCODE_TEST_AUTH` is an
`opencode:<password>` Basic auth value; `OPENCODE_WRONG_AUTH` is a deliberately invalid one.

---

## 1. Setup and isolation

| Item | Value |
| --- | --- |
| Binary | `opencode` v2.7.0 (`opencode --version` → `opencode v2.7.0`); pre-existing working CLI/state left untouched |
| Download URL | `https://github.com/anomalyco/opencode/releases/download/v2.7.0/opencode-linux-x64.tar.gz` |
| Tarball SHA256 | `da3079ad0a80fa2c4c751ac5a14e1d6f7877f2529cbc417a039fe563e7171c60` (matches release `SHA256SUMS`) |
| Release metadata | tag `v2.7.0`, published `2026-12-29T08:51:22Z` |
| Source inspected read-only | `https://github.com/anomalyco/opencode` tag `v2.7.0` shallow clone |
| OpenCode port | `127.0.0.1:14096` |
| Mock LLM port | `127.0.0.1:14097` |
| Isolated dirs | `/tmp/opencode/spike-2026-12-29/{home,config,data,state,cache,tmp}` with XDG overrides and `env -i` |
| Test repo | `/tmp/opencode/spike-2026-12-29/test-repo` (git init, `README.md`, `note.txt`) |

A pre-existing unrelated local service was only observed with `ss`; it was never contacted or
modified.

Exact server invocation (test-only credential passed from the shell environment):

```bash
env -i \
  PATH="/usr/bin:/bin:/tmp/opencode/spike-2026-12-29/bin" \
  HOME=/tmp/opencode/spike-2026-12-29/home \
  XDG_CONFIG_HOME=/tmp/opencode/spike-2026-12-29/config \
  XDG_DATA_HOME=/tmp/opencode/spike-2026-12-29/data \
  XDG_STATE_HOME=/tmp/opencode/spike-2026-12-29/state \
  XDG_CACHE_HOME=/tmp/opencode/spike-2026-12-29/cache \
  TMPDIR=/tmp/opencode/spike-2026-12-29/tmp \
  OPENCODE_PASSWORD="$OPENCODE_TEST_PASSWORD" \
  opencode serve --hostname 127.0.0.1 --port 14096 --print-logs --log-level debug
```

Startup created/migrated the isolated SQLite DB (`database schema bootstrap ... migrations=81`) and logged `server listening on http://127.0.0.1:14096`. No files outside the spike directory were written by the server.

### Mock provider

OpenCode v2.7.0 uses the v2 `providers` (plural) config shape with a built-in runtime package, not the v1 `provider`/`npm` shape. Working config (sanitized fixture: `fixtures/opencode-config.mock.json`):

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "model": "mockmock/mock-model",
  "providers": {
    "mockmock": {
      "name": "Mock Provider",
      "package": "@opencode/ai/providers/openai-compatible",
      "settings": {
        "baseURL": "http://127.0.0.1:14097/v1",
        "apiKey": "<redacted>"
      },
      "models": {
        "mock-model": { "name": "Mock Model", "limit": { "context": 64000, "output": 4096 } }
      }
    }
  },
  "permissions": [
    { "action": "*", "resource": "*", "effect": "allow" },
    { "action": "shell", "resource": "*", "effect": "ask" }
  ]
}
```

The local Python mock implements `POST /v1/chat/completions` in OpenAI Chat Completions SSE format (`stream: true`, `stream_options: {include_usage: true}`) and `GET /v1/models`. It supports text, slow, tool-call (`shell`, `question`, `execute`, `read`), and two-parallel-tool-call scenarios controlled via `POST /__scenario`.

Verified request characteristics (see `fixtures/mock-request-shape.json`):

- `POST /v1/chat/completions`, `Authorization: Bearer <redacted>` (present), `user-agent: opencode/latest/2.7.0/cli`.
- Body keys: `max_completion_tokens`, `messages`, `model`, `stream`, `stream_options`, `tools`. `tool_choice` omitted by default.
- Tool names advertised to the model: `edit`, `glob`, `grep`, `question`, `read`, `shell`, `skill`, `subagent`, `websearch`, `write`, `execute`.
- `messages` starts with a long system message (~7725 chars for the simple prompt), then `user`. Tool results come back as `role: "tool"`.
- `execute` is advertised as a normal JSON-schema function (`{code: string}`) even with a freeform text field in its definition.

The mock provider worked fully: text generation, streaming deltas, tool calls, permission prompts, forms, interrupt, and restart tests.

---

## 2. Auth and health

Commands (test credentials passed through shell variables):

```bash
curl -i http://127.0.0.1:14096/api/info
curl -i --user "$OPENCODE_TEST_AUTH" http://127.0.0.1:14096/api/info
curl -i --user "$OPENCODE_WRONG_AUTH" http://127.0.0.1:14096/api/info
curl -i --user "$OPENCODE_TEST_AUTH" http://127.0.0.1:14096/openapi.json
```

| Probe | Status | Content-Type | Body / notes |
| --- | --- | --- | --- |
| `GET /api/info` no auth | 401 | `application/json` | `{"_tag":"UnauthorizedError","message":"Authentication required"}` + `www-authenticate: Basic realm="Secure Area"` |
| `GET /api/info` wrong password | 401 | `application/json` | same body/header |
| `GET /api/info` wrong username | 401 | `application/json` | same body/header |
| `GET /api/info` correct Basic auth | 200 | `application/json` | `ServerInfo`: `{version:"2.7.0", pid, hostname, urls, paths:{tmp}, capabilities:{persistentPty:true}}` (fixture `server-info.json`) |
| `GET /api/event` no auth | 401 | `application/json` | same unauthorized JSON |
| `GET /openapi.json` no auth | 401 | `application/json` | same unauthorized JSON |
| `GET /openapi.json` with auth | 200 | `application/json` | 592324 bytes; OpenAPI `3.1.0`, `info.version="0.0.1"`, **175 paths**; `components.securitySchemes` is `{}` and global `security` is `[]` |

**Surprising behavior — old V1 paths return HTML SPA fallback with 200, even without auth:**

- `/global/health`, `/session`, `/config`, `/app`, `/doc` → `200 OK`, `content-type: text/html`, body is the web UI `index.html` (`<!doctype html><html lang="en"...>`). Same result with or without Basic auth.
- `/` → same `200 text/html` SPA index without auth.
- `/api/health`, `/api/doc` → `404 Not Found` with empty body (after auth).
- Therefore a health check **must** require JSON `Content-Type` and validate `version` (e.g. `2.7.0`) / expected fields; status 200 and path alone are not sufficient.

**Auth behavior notes (verified unless marked):**

- Basic auth username is `opencode`; wrong username is rejected identically to wrong password.
- `?auth_token=<base64("opencode:<password>")>` is accepted as a query parameter on `/api/info` and `/api/event` (valid → 200; invalid → 401). This allows EventSource clients to authenticate without headers, but puts the credential in the URL (avoid logging query strings).
- Source (not live-verified): `www-authenticate` header is omitted when the request has `sec-fetch-mode` set to a non-`navigate` value (browser fetch), so browsers do not show a native Basic prompt.
- Source: if `OPENCODE_PASSWORD` is unset, foreground `opencode serve` generates a random password and prints it to stdout; with env set it is not printed.

---

## 3. Sessions and prompt semantics

### Session creation / idempotency

```bash
curl -sS --user "$OPENCODE_TEST_AUTH" -H 'Content-Type: application/json' \
  -X POST http://127.0.0.1:14096/api/session \
  -d '{"id":"ses_test_1","location":{"directory":"<test-repo>"},"title":"Spike session 1"}'
```

- `POST /api/session` → `200`, `{ "data": Session.Info }` with `id`, `projectID`, `cost:0`, `tokens`, `time:{created,updated}`, `title`, `location:{directory}` (fixtures `session-create-request.json`, `session-create-response.json`).
- Repeating the same client `id` → `200` and returns the **original** session unchanged; a different title in the retry is ignored (no error, no duplicate).
- Creating a different `id` (`ses_test_2`) creates a second session.
- `GET /api/session?limit=10` → `{data:[...newest first...], cursor:{previous,next}}` where cursor values are opaque base64 JSON (fixture `session-list-response.json`).
- `GET /api/session/{id}` → `{data: Session.Info}`.
- `GET /api/session/active` → `{"data":{}}` when idle; while running → `{"data":{"ses_test_1":{"type":"running"}}}` (one entry per active session).

### Prompt call and idempotency

```bash
curl -sS --user "$OPENCODE_TEST_AUTH" -H 'Content-Type: application/json' \
  -X POST http://127.0.0.1:14096/api/session/ses_test_1/prompt \
  -d '{"id":"msg_test_1","text":"Hello spike","delivery":"queue","resume":true}'
```

- Returns **immediately** (`200`) with the queued inbox item, not the final answer (fixture `prompt-queue-response.json`):

```json
{"data":{"id":"msg_test_1","sessionID":"ses_test_1","time":{"created":1798542350735},"type":"user","payload":{"text":"Hello spike"},"delivery":"queue"}}
```

- Final state is read from `GET /api/session/{id}/message` (newest-first `{data, cursor}`). Observed message types:
  - `user`: `{id, type:"user", text, time:{created}}`
  - `assistant`: `{id, type:"assistant", agent, model:{id,providerID}, content:[...], snapshot:{start,end,files}, finish, rawFinish, cost, tokens, time:{created,firstToken,streamed,completed}}`
  - `idle`: `{id, type:"idle", outcome:"succeeded"|"interrupted"|..., time:{created}}`
  - Tool parts live in assistant `content` with `type:"tool"`, `id` (call ID), `name`, `state:{status, input, content|error, metadata, ...}`.
- Repeating the **same `msg_` id after completion** on the same session → `200` returns the original inbox item and does **not** trigger a new model call (mock request count unchanged).
- Reusing the same `msg_` id in a **different session** → `409 ConflictError`:
  `{"_tag":"ConflictError","message":"Prompt message ID conflicts with an existing durable record: msg_test_1","resource":"msg_test_1"}`.
- `resume:false` (`msg_resume_false`, `delivery:"queue"`): `200`, item appears in `GET /api/session/{id}/inbox`, no `session.execution.started`, no model call, `/api/session/active` stays `{}`, message list stays empty. The next prompt with `resume:true` on that session delivers the old queued item and the new item as separate steps (two model calls, each item delivered one at a time).

### `queue` vs `steer` while busy

Test: slow mock response (10 s) for `msg_slow_1`, then `msg_queue_1` (`delivery:"queue"`), then `msg_steer_1` (`delivery:"steer"`).

- While busy, both queue and steer items sit in `GET /api/session/{id}/inbox` (each with its `delivery` field).
- The in-flight model call was **not aborted** by steer. When the first step ended, `steer` was delivered first (`session.inbox.delivered` for `msg_steer_1`) and a new step/model call started. When that step ended, the `queue` item was delivered next (`msg_queue_1`) and ran as a third step. `session.execution.succeeded` fired only after all three steps.
- One `session.execution.started`/`succeeded` (or `.interrupted`/`.failed`) pair wraps the whole active run; only one active run per session was observed even with concurrent prompt posts.
- Mock request `messages` showed accumulation: step 1 `[system, user(slow)]`, step 2 `[system, user(slow), assistant, user(steer)]`, step 3 adds steer assistant + user(queue). (Steer is delivered "before the agent's next model call", at the next step boundary; it does not interrupt an in-flight stream in this test.)

---

## 4. SSE `/api/event` (volatile)

```bash
curl -N --user "$OPENCODE_TEST_AUTH" http://127.0.0.1:14096/api/event
```

Headers: `content-type: text/event-stream`, `cache-control: no-cache, no-transform`, `x-accel-buffering: no`, `x-content-type-options: nosniff`.

- First event on every connection: `data: {"id":"evt_...","type":"server.connected","data":{"stream":"<random-uuid>"}}` (no `created`).
- Heartbeat is an SSE **comment** line `: heartbeat`, sent immediately on connect (~0.01 s) and then every **15.0 s** (observed at 15.02, 30.01, ...). No `event:` or `id:` lines were emitted; all messages are default `message` events with one `data:` JSON line.
- Event envelope fields (actual): `id` (`evt_...`), `created` (epoch ms), `type`, optional `location:{directory}`, optional `metadata`, optional `durable:{aggregateID, seq, version}` (on durable session events), and `data`.
  - Example: `session.inbox.enqueued` carries `durable:{aggregateID:"ses_test_1", seq:1, version:1}`; `session.execution.started` seq 2; `session.text.delta` and `session.usage.updated` are ephemeral and have **no** `durable` field.
- Simple text turn event order (fixture `sse-text-raw.sse`, `sse-text-events.jsonl`, `sse-text-sequence.json`):
  `server.connected` → `: heartbeat` → `session.inbox.enqueued` → `session.execution.started` → `session.instructions.updated` → `session.inbox.delivered` → `session.step.started` → `session.step.first-token` → `session.text.started` → `session.text.delta` → `session.text.ended` → `session.step.streamed` → `session.step.ended` → `session.usage.updated` → `session.execution.succeeded`.
- Tool call adds: `session.tool.input.started`, `session.tool.input.ended`, `session.tool.called`, `session.tool.progress` (Code Mode), `session.tool.success` or `session.tool.failed`, `permission.asked`/`permission.replied`, `form.created`/`form.replied`/`form.cancelled`, `shell.created`/`shell.exited`, `experimental.job.updated`.
- Other events observed in the volatile stream: `session.created`, `project.updated`, `provider.updated`, `model.updated`, `agent.updated`, `command.updated`, `skill.updated`, `integration.updated`, `artifact.updated`, `websearch.updated`, `reference.updated`, `plugin.updated`, `session.instructions.updated`, `session.inbox.delivered`, `session.step.failed`, `session.execution.interrupted` (full counts in `fixtures/event-types-observed.json`).
- No replay on reconnect (verified): a slow run was started with stream A connected; A was killed mid-run; stream B connected ~3 s later. B received `server.connected`, `: heartbeat`, then only events emitted after B connected (`session.text.delta` "MOCK_SLOW_END", `session.text.ended`, `session.step.streamed`, `session.step.ended`, `session.usage.updated`, `session.execution.succeeded`). B did not receive the missed `inbox.enqueued`, `execution.started`, `text.delta` "MOCK_SLOW_START". Reconnecting after completion yielded only `server.connected` + heartbeat (fixture `sse-disconnect-reconnect.json`).
- `/api/event?types=...` query filter exists in protocol source (not exercised live).
- Events from other loaded locations were observed on the global stream (e.g. `project.updated` for the default location while working in test-repo).

**Implication for GhostLink:** treat `/api/event` as an optimization/live signal only. It cannot recover missed events; use polling of session state/messages and re-fetch on reconnect.

---

## 5. Experimental durable log `/api/experimental/session/{id}/log`

```bash
curl --user "$OPENCODE_TEST_AUTH" "http://127.0.0.1:14096/api/experimental/session/ses_test_2/log?after=0"
curl --user "$OPENCODE_TEST_AUTH" "http://127.0.0.1:14096/api/experimental/session/ses_test_1/log?after=47&follow=true"
```

Observed on default `opencode serve`:

- Response is `text/event-stream`, but only one event is emitted, e.g. `data: {"type":"log.synced","aggregateID":"ses_test_2","seq":19}` (fixture `experimental-log-synced.json`). No stored events were replayed for any `after` value (0, 1, 10, 18, 19, 999999, omitted).
- With `follow=true`, the stream stays open after `log.synced` but emits **no** live events when new prompts run.
- `log.synced` `seq` reflects the aggregate's sequence counter (e.g. `event_sequence` had `ses_test_2=19`, `ses_test_1=37 → later 47`), not persisted events.
- Root cause verified in source and isolated DB:
  - `ServerProcess` calls `Bus.configured({ persist: options.events?.persist })`; `persist` defaults to `false`.
  - Isolated SQLite: `event` table has **0 rows**; `event_sequence` has rows for project/sessions.
  - `workerd` profile sets `events: {persist: true}`; the CLI `serve` flags do not expose `events.persist` in v2.7.0.
- Caveat: durable session events still carry `durable:{aggregateID, seq, version}` in the volatile stream, and `log.synced` reports the watermark, but historical payload replay requires persistence to be enabled by an embedder (not by `opencode serve`). Do not rely on this endpoint for durable replay with default `opencode serve` in v2.7.0.

---

## 6. Interrupt

```bash
curl -sS --user "$OPENCODE_TEST_AUTH" -X POST "http://127.0.0.1:14096/api/session/ses_test_2/interrupt?resume=false"
```

- Running slow run: `200 {"interrupted":true}`.
- Idle session, or second interrupt after the first: `200 {"interrupted":false}`.
- Events emitted around interrupt (fixture `interrupt-events.json`):
  `session.text.ended` (partial text collected so far) → `session.step.streamed` → `session.step.failed` with `{"error":{"type":"aborted","message":"Step interrupted"}}` → `session.execution.interrupted` with `{"reason":"user"}`.
- State afterwards: `/api/session/active` → `{}`; inbox stays empty for the interrupted item; assistant message ends with `finish:"error"`, `error:{"type":"aborted","message":"Step interrupted"}` and partial content; new idle message has `outcome:"interrupted"`.
- `resume=true` behavior (resuming pending steering/compaction) was **not exercised live**; protocol docs say `true` continues pending steer/compaction/moves while queued items keep waiting.

---

## 7. Restart / reconciliation

Test: created `ses_restart`, started a slow mock run (`msg_restart_slow`), confirmed `/api/session/active` showed `ses_restart: running`, then `SIGKILL` (`kill -9`) the isolated server PID; mock mode was switched to fast text for any resumed request; restarted `opencode serve` on the same isolated dirs and port.

Observed after restart (summary fixture `restart-reconcile.json`):

- `/api/info` returned new PID and v2.7.0.
- `/api/session/active` → `{"data":{}}` (no active execution).
- `/api/session/ses_restart/inbox` → `{"data":[]}`.
- `/api/session/ses_restart/message` showed the user message and a partial assistant message (`content:[{type:"text",text:""}]`, `time:{created,firstToken}`) with **no** `finish`/`completed`, no synthetic "server restarted" message, and no resumed model request (mock log had no new request).
- SQLite `session_v2` row: `time_suspended=1798542558071`, `resume_attempts=0`, `doorbell=0`.
- `/api/permission/request` and `/api/form` returned `{"data":[]}` (note: no pending permission/form existed at that moment; persistence of pending permissions/forms across restart is **not verified**).
- Sending a new prompt (`msg_after_restart`, `resume:true`) afterwards worked normally: execution started, new assistant reply completed, and the old partial assistant message then had `finish:"error"`.

**Important source-confirmed nuance:** `SessionRestart.resumeSuspendedSessions` is implemented but inert until called. It is invoked from `installRestartContinuity`, which `ServerProcess.start` runs only when a `lifecycle` argument is provided. The CLI passes `lifecycle` (registration `onListen`) only when `mode === "service"` (`opencode serve --service`); foreground `opencode serve` passes `undefined`. So in v2.7.0:

- Default foreground `opencode serve`: **does not auto-resume** claimed sessions after crash/SIGKILL (live-verified).
- `--service` managed mode: source indicates it invokes `resumeSuspendedSessions` at boot (not live-verified in this spike; requires service-mode setup/registration).

---

## 8. Permissions (live)

Test config had global `permissions`: `* allow` then `shell * ask`; `POST /api/session` can also add session-level `permissions` (applied after agent rules; last matching rule wins). Note: top-level config `permissions` are appended to **every** agent's permission list (source `config/plugin/agent.ts`); `/api/agent` shows the effective lists (fixture `agent-policies.json`).

### Shell permission request, `once`

Mock emitted a direct `shell` tool call with `{"command":"printf 'spike-permission-ok\\n'","description":"spike harmless command"}`.

- Events `session.tool.input.started` → `session.tool.input.ended` → `session.tool.called` → `permission.asked`.
- `permission.asked` event (fixture `permission-asked-shell.json`):

```json
{
  "id": "evt_test_149",
  "created": 1798542607304,
  "type": "permission.asked",
  "location": {"directory": "/home/test/project"},
  "data": {
    "id": "per_test_001",
    "sessionID": "ses_perm_1",
    "action": "shell",
    "resources": ["printf 'spike-permission-ok\\n'"],
    "save": ["printf *"],
    "source": {"type": "tool", "messageID": "msg_gen_012", "id": "call_test_005"}
  }
}
```

- **Where the full command lives:** `data.resources[0]` is the full shell command string; `data.save[0]` is the "always" prefix glob (`printf *`); the command is also in the tool call input (`assistant.content[].state.input.command`). No `metadata` field was present for a successfully scanned shell command.
- Pending queries: `GET /api/session/{id}/permission` → `{data:[Permission.Request]}`; `GET /api/permission/request?location[directory]=...` → `{location, data:[...]}` (fixture `permission-shell-list.json`).
- Reply endpoint (note **`decision`**, not `reply`, in request body):

```bash
curl -sS -w '%{http_code}\n' --user "$OPENCODE_TEST_AUTH" -H 'Content-Type: application/json' \
  -X POST "http://127.0.0.1:14096/api/session/ses_perm_1/permission/<requestID>/reply" \
  -d '{"decision":"once"}'
```

- Reply `once` → `204 No Content` (empty body); event `permission.replied` with `{"sessionID":..., "requestID":..., "reply":"once"}` (fixture `permission-replied-once.json`).
- Tool then executes exactly once; assistant tool part has `state.status:"completed"`, `metadata:{status:"completed",truncated:false,exit:0}`, `content:[{type:"text",text:"spike-permission-ok\n"}]`; next model call receives the tool result; final assistant message completes. Test repo was unchanged (command only printed to stdout; no file side effect).
- Second reply to the same request ID → `404 PermissionNotFoundError`:
  `{"_tag":"PermissionNotFoundError","requestID":"per_test_001","message":"Permission request not found: per_test_001"}`.
- `GET /api/permission/saved` after `once` → `{"data":[]}`.

### `always` and saved rules

- Reply `{"decision":"always"}` → `204`; event `permission.replied` has `"reply":"always"` (fixture `permission-replied-always.json`).
- `GET /api/permission/saved?location[directory]=<test-repo>` returns (fixture `permission-saved-list.json`):

```json
{"data":[{"id":"psv_test_001","projectID":"proj_test_1","action":"shell","resource":"printf *","time":{"created":1798542622304,"updated":1798542622304}}]}
```

- A subsequent matching `shell` command executed with no `permission.asked` and no pending request (auto-approved by saved rule).
- Cleanup: `DELETE /api/permission/saved/{id}` → `204`; list becomes `{"data":[]}`; the next matching command prompted again (verified). `PATCH /api/permission/saved/{id}` exists in API/source but was not exercised.

### `reject` and session-wide effect

- Reply `{"decision":"reject"}` → `204`; `permission.replied` has `"reply":"reject"` (fixture `permission-replied-reject.json`).
- Tool call fails with `{type:"aborted", message:"The user declined this tool call"}`; step ends with `finish:"error"`, `rawFinish:"tool_calls"`, error `{type:"aborted",message:"Step interrupted"}`; `session.execution.interrupted` with `reason:"user"`; idle `outcome:"interrupted"`; no follow-up model call.
- **Two pending requests in one assistant message** (two parallel shell tool calls) were created successfully: two `permission.asked` events and two entries in `GET /api/session/{id}/permission`, both tool parts `status:"running"`.
- Rejecting the first one: only one `permission.replied` event (for the rejected request) was emitted; the second tool failed with `{type:"aborted", message:"Tool execution interrupted"}`; pending list became `{"data":[]}`; execution interrupted with `reason:"user"`. Thus `reject` has a **session-wide effect cancelling other pending permission requests** in that session (fixture `permission-two-pending-reject-sequence.json`).
- Sequential double-reply was tested (`404` after settle); simultaneous racing replies were not tested.

---

## 9. Code Mode permissions in v2.7.0 (`execute`, `opencode_api`, `external_directory`)

Source + live findings:

### `execute`

- `execute` is a permission **action name gate**, not a per-call approval prompt. Source: `codeModeAvailable(policy) = !PermissionPolicy.isActionDenied(policy, "execute")`; if Code Mode is unavailable, codemode tools become direct tools and `Tool.check` returns `"Code Mode is disabled for this agent"` when `execute` is called.
- Built-in `explore` agent explicitly allows `execute` after its `* deny`; `build` has `* allow` by default, so Code Mode is available with no per-call prompt. No `permission.asked` with `action:"execute"` was observed.
- In plain Code Mode, the `file(path)` global was **not** available (`ReferenceError: Unknown identifier 'file'`); source says Bun file services are only supplied in full Code Mode. `fetch("opencode:///...")` is the built-in way to call the OpenCode API.

### `opencode_api`

- Verified live: `fetch("opencode:///api/info")` inside `execute` under default `* allow` policy succeeded with no permission prompt; result `status=200 body={...ServerInfo...}`; execute tool metadata recorded `toolCalls:[{tool:"fetch",status:"completed",input:{method:"GET",url:"opencode:///api/info"}}]` (fixture `codemode-opencode-api-results.json`).
- Session-level `permissions:[{"action":"opencode_api","resource":"*","effect":"ask"}]` produced a real permission request (fixture `permission-asked-opencode-api.json`):

```json
{
  "type": "permission.asked",
  "data": {
    "id": "per_test_006",
    "sessionID": "ses_cm_2",
    "action": "opencode_api",
    "resources": ["GET /api/info"],
    "save": ["GET /api/info"],
    "metadata": {"input": {"method": "GET", "url": "opencode:///api/info"}},
    "source": {"type": "tool", "messageID": "msg_gen_024", "id": "call_test_002"}
  }
}
```

- Replying `once` let the fetch complete. `opencode_api` `deny` caused the fetch promise inside execute to reject with `Permission denied: opencode_api`, and execute metadata recorded `toolCalls:[{tool:"fetch",status:"error",...}]`.
- Curated allowlist (`CodeModeApi.allowed`) exposes read/select session routes, prompt/fork/interrupt, inbox, message/form/permission GETs, form reply POST, location/project/worktree/vcs, agent/model/provider/etc. It does **not** include permission reply/saved mutations or session permission creation.

### Self-approval via `opencode://`

Tested inside `execute` on an isolated session (code attempted two actions, caught errors; fixture `codemode-opencode-api-results.json`):

1. `fetch("opencode:///api/session/<id>/permission/<requestID>/reply", {method:"POST", ...})` → rejected before any HTTP call with:
   `opencode:// does not expose POST /api/session/.../permission/.../reply. It only exposes a curated subset of the OpenCode API (see skill://opencode/api.md); use a built-in tool instead.`
2. `fetch("opencode:///api/session/<id>", {method:"PATCH", body: JSON.stringify({permissions:[...]})})` → rejected with:
   `opencode:// cannot set session permissions.`

Source additionally confirms: `opencode://` URLs cannot include `auth_token`, only canonical `/api/` paths are accepted, directories supplied through query/header/body are checked against `external_directory`, and the server's credential is injected by the server router after the script hands the request over (the script never sees it).

**Residual risk to consider:** under the default `build` agent policy (`* allow`), `opencode_api` is allowed by default, so an agent can call the curated read/session/form-reply routes via `opencode://` without a prompt. It cannot approve permissions or change session permissions through `opencode://`, but a stricter GhostLink policy should explicitly set `opencode_api` to `ask` or `deny` (e.g. the built-in `plan` agent sets `{action:"opencode_api",resource:"*",effect:"deny"}`). Also note `POST /api/session/{id}/form/{formID}/reply` is in the allowlist (agent could answer its own question tool via form API if it had the form ID; form IDs are visible via allowed `GET /api/session/{id}/form*`). Not an approval bypass, but worth a policy decision.

### `external_directory`

- Verified live with session permissions `[{"action":"shell","resource":"*","effect":"allow"},{"action":"external_directory","resource":"*","effect":"ask"}]` and a direct `read` tool call to `/home/test/outside.txt` (outside test-repo): `permission.asked` with (fixture `permission-asked-external-directory.json`):

```json
{
  "id": "evt_test_397",
  "type": "permission.asked",
  "location": {"directory": "/home/test/project"},
  "data": {
    "id": "per_test_007",
    "sessionID": "ses_ext_1",
    "action": "external_directory",
    "resources": ["/home/test/*"],
    "save": ["/home/test/*"],
    "source": {"type": "tool", "messageID": "msg_gen_032", "id": "call_test_004"}
  }
}
```

- Resource is the **parent directory glob** (`.../*`), not the single file; `save` matches it. Replying `once` allowed the read.
- Surprising nuance: a `shell` command `cat /home/test/outside.txt` under the same `external_directory: ask` session policy did **not** raise an `external_directory` permission request (it executed directly); shell scanner only derives external-directory requests for directory-style operands it recognizes. File tools (`read`/`edit`/`write`) do call `authorizeExternal`. Do not assume `external_directory` rules cover arbitrary shell file arguments.
- Path actions source list: `["external_directory", "read", "edit"]` (plus `shell` separately). Config v1→v2 normalization maps legacy permission names: `bash`→`shell`, `write`/`patch`/`apply_patch`→`edit`, `task`→`subagent` (source `v1/config/migrate.ts`).

---

## 10. Forms (`question` tool → form API)

Mock emitted a `question` tool call with one question (`header:"Spike choice"`, options `Alpha`, `Beta`, `multiple:false`).

- Events: `session.tool.input.started` → `session.tool.input.ended` → `session.tool.called` → `form.created` (`data:{form: Form.Info}`).
- Form info (fixture `form-created.json`, pending detail `form-detail-pending.json`):

```json
{
  "id": "frm_test_001",
  "sessionID": "ses_form_1",
  "title": "Questions",
  "metadata": {"kind": "question", "tool": {"messageID": "msg_gen_036", "id": "call_test_003"}},
  "fields": [{
    "key": "q0",
    "title": "Spike choice",
    "description": "Which spike option should be chosen?",
    "type": "string",
    "options": [
      {"value": "Alpha", "label": "Alpha", "description": "First option"},
      {"value": "Beta", "label": "Beta", "description": "Second option"}
    ],
    "custom": true
  }]
}
```

- Endpoints: `GET /api/session/{id}/form` → `{data:[Form.Info]}`; `GET /api/form?location[directory]=...` → `{location, data}`; `GET /api/session/{id}/form/{formID}` → `{data: Form.Detail}` with `state:{status:"pending"}`; detail remains readable after settle (`answered`/`cancelled`).
- Reply `POST /api/session/{id}/form/{formID}/reply` body `{"answer":{"q0":"Alpha"}}` → `204 No Content`; event `form.replied` with `{"id":..., "sessionID":..., "answer":{"q0":"Alpha"}}` (fixture `form-replied.json`).
- Question tool then succeeds with content `User has answered your questions: "Which spike option should be chosen?"="Alpha". You can now continue with the user's answers in mind.` and metadata `answers:[["Alpha"]]`; model continues and completes (fixture `messages-form-reply.json`).
- Second reply after answer → `409 FormAlreadySettledError` (`{"_tag":"FormAlreadySettledError","id":"...","message":"Form already settled: ..."}`).
- Cancel `DELETE /api/session/{id}/form/{formID}?message=Spike%20cancelled%20form` → `204 No Content`; event `form.cancelled {id, sessionID}` (fixture `form-cancelled.json`); detail state `{status:"cancelled", message:"Spike cancelled form"}`; question tool fails with `{type:"tool.execution", message:"Spike cancelled form"}` and the model continues after the tool error (returned final text). Reply/cancel again after cancel → `409 FormAlreadySettledError`.
- Forms are also listed globally via `GET /api/form` (location-scoped). Note `POST /api/session/{id}/form` can create forms via API too (protocol source; not exercised live).

---

## 11. Other observations

- `GET /api/model?types=chat` returned `{location, data:[...]}`; `/api/model/default` returned the configured mock model; `/api/provider` lists providers with settings (including our mock provider). If `location[directory]` is not supplied, location-scoped endpoints operate on the server's cwd (launch directory), so GhostLink should pass `location[directory]` explicitly or create sessions in the correct location.
- Model default config includes `model` reference; our mock provider model appeared with variants `low`/`medium`/`high` automatically.
- Config hot-reload/location boot worked: endpoints booted location services on first use, spawning `git` commands in test-repo.
- `POST /api/session` with a client id that already exists is idempotent for retries; `POST .../prompt` with a client message id is also idempotent and conflict-safe across sessions.
- Server logs with `--print-logs --log-level debug` include full event payloads and request traces; debug logging may contain sensitive prompt/command text, so production logging should stay at info/warn or be redacted.
- OpenAPI has no `securitySchemes`; clients must add Basic auth manually. It is served at `/openapi.json` (auth-protected) and includes 175 paths; `/doc` is NOT the OpenAPI JSON (it returns the HTML SPA).
- `opencode serve` foreground requires `OPENCODE_PASSWORD` or generates one; `--service` mode manages its own password/registration.

---

## 12. Verified vs Unverified

### Verified live (isolated v2.7.0 binary + mock provider)

- Binary version/checksum and isolated server startup; no interaction with the pre-existing local
  service or real user state.
- `/api/info` auth matrix (401 no/wrong auth; 200 JSON correct auth; version 2.7.0; Content-Type JSON), `auth_token` query auth for `/api/info` and `/api/event`.
- Old V1 paths return HTML SPA with 200 (including without auth); `/api/health` & `/api/doc` 404; `/openapi.json` 401 without auth / 200 JSON with empty securitySchemes.
- Session create idempotency by client `id`, session list/pagination cursor shape, single get, active list.
- Prompt returns inbox item immediately; message transcript shape/types; prompt id idempotency and cross-session 409 conflict; `resume:false` queueing without execution; later `resume:true` delivery; `queue` vs `steer` busy semantics (steer at next step boundary, not aborting in-flight stream; single active execution).
- SSE `/api/event`: initial `server.connected`, immediate + 15 s `: heartbeat`, event envelope incl. `durable` metadata on durable events, no `event:`/`id:` lines, no replay after disconnect/reconnect, event sequences for text/tool/permission/form/interrupt flows.
- Experimental durable log with default `opencode serve`: only `log.synced` watermark, no replay/live events; `event` table empty; `events.persist` default false and not exposed via serve CLI (source + DB).
- Interrupt running (`{interrupted:true}`) and idle (`{interrupted:false}`), resulting events/state/message partial/finish error/interrupted outcome.
- SIGKILL + restart on same dirs: no auto-resume in foreground serve; partial message remains; active/inbox empty; new prompt works; source confirms restart continuity only when lifecycle/`--service` mode.
- Real shell permission prompt via mock tool call; `asked` payload shape; `once`/`always`/`reject` semantics; saved rule list/delete; second reply 404; two parallel pending requests and session-wide cancel on reject; reply body uses `decision` while events use `reply`.
- Code Mode: `opencode_api` action allow/ask/deny live; permission payload metadata; curated `opencode://` allowlist blocks permission reply POST and session permissions PATCH; `external_directory` action live via read tool with directory-glob resource; shell `cat` outside repo did not trigger it; plain Code Mode lacks `file()` global.
- Forms via `question` tool: `form.created`/`form.replied`/`form.cancelled`, reply/cancel/double-settle 409, detail states, tool result/error behavior.
- Mock OpenAI-compatible provider wire format accepted by v2.7.0; tool catalog names and schemas captured.

### Unverified / limitations

- **Telegram crate live check** — no test bot token; not attempted. Desk-verified only (frankenstein 0.54.0 types), no outbound Telegram calls made.
- **Provider credentials with real providers** — deliberately not used; mock provider only.
- `opencode serve --service` / managed service auto-resume live behavior — source indicates `resumeSuspendedSessions` runs there, but not exercised live.
- Pending permissions/forms surviving a server restart — not tested (none were pending at crash time).
- Interrupt with `resume=true`, inbox delivery after resume, and interrupt behavior with queued/steer items — not exercised.
- `execute` with `ask` policy (whether it prompts or just isn't a per-call action); only source inspection + default `allow` behavior; `execute` deny gate not tested end-to-end via session with universal deny.
- `opencode_api` methods other than GET (POST/PATCH/DELETE/directory checks) and other allowlisted routes; only GET `/api/info` and self-approval rejection tested.
- Saved rule `PATCH /api/permission/saved/{id}`; concurrent/double replies to same permission; permission creation endpoint `POST /api/session/{id}/permission` live; non-shell permission metadata (e.g. unparseable shell `metadata.reason`).
- Form field types other than simple string options; API-created forms; form cancellation without message (dismissal defect path).
- `/api/event?types=...` filter; SSE slow-consumer overflow behavior; rate limiting/queue overflow; `--stdio` mode; non-x64 binaries.
- OpenAPI schema completeness beyond sampled endpoints (175 paths present, none validated against live behavior).

---

## 13. Security takeaway for GhostLink (Phase 0.2)

1. **Health check must validate JSON**: old paths (`/global/health` etc.) and `/` return `200 text/html` even without auth. Check `200`, `application/json`, and `version == "2.7.0"` (or expected version) on `/api/info`.
2. **Auth is Basic only in practice** (plus `?auth_token=` query for EventSource). Send Basic in headers where possible; avoid logging URLs. Do not expect `securitySchemes` in the OpenAPI document.
3. **Permissions API:** reply body field is `decision` (`once|always|reject`), event field is `reply`; `reject` cancels all pending permissions in the session, so the UI/store must clear sibling pending prompts on reject. Full shell command is in `resources[0]` and must be displayed to the user before approval; `save[0]` shows the "always" pattern. `always` persists a project-scoped saved rule visible via `/api/permission/saved`; provide cleanup/manage UI.
4. **SSE is volatile:** connect for live updates, reconcile via message/session polling after reconnect; do not rely on it or on `/api/experimental/session/{id}/log` for replay under default `opencode serve` (persist is off). Heartbeats every ~15 s can be used as liveness signal.
5. **Restart recovery is not automatic in foreground `opencode serve`:** after a crash, active runs are lost and sessions can be left with a partial assistant message; GhostLink must show interrupted state and avoid auto-replaying prompts ("prompt after failure is not repeated automatically" invariant aligns with this). Consider managed `--service` mode or explicit reconciliation if needed.
6. **Code Mode risk surface:** build agent defaults to `* allow`; apply global/session policies to set `opencode_api` and other actions conservatively. `opencode://` curated allowlist prevents direct permission self-approval (`POST permission reply` and `PATCH session.permissions` blocked), but `opencode_api` should still be restricted, and shell `cat` outside repo bypassed `external_directory` in our test whereas file tools enforce it.
7. **Keep debug logs off** in production: `--log-level debug --print-logs` logs full event payloads (commands, prompt text).

---

## 14. Fixture index

All 36 fixtures live in [`fixtures/`](fixtures/) (34 JSON, 1 SSE, 1 JSONL), sanitized and copied
unchanged.

- Info, auth, API surface:
  [server-info.json](fixtures/server-info.json),
  [auth-unauthorized-401.json](fixtures/auth-unauthorized-401.json),
  [openapi-summary.json](fixtures/openapi-summary.json),
  [error-shapes.json](fixtures/error-shapes.json)
- Sessions and prompts:
  [session-create-request.json](fixtures/session-create-request.json),
  [session-create-response.json](fixtures/session-create-response.json),
  [session-list-response.json](fixtures/session-list-response.json),
  [prompt-queue-response.json](fixtures/prompt-queue-response.json),
  [messages-text.json](fixtures/messages-text.json),
  [messages-permission-once.json](fixtures/messages-permission-once.json),
  [messages-form-reply.json](fixtures/messages-form-reply.json)
- SSE and durable log:
  [sse-text-raw.sse](fixtures/sse-text-raw.sse),
  [sse-text-events.jsonl](fixtures/sse-text-events.jsonl),
  [sse-text-sequence.json](fixtures/sse-text-sequence.json),
  [sse-disconnect-reconnect.json](fixtures/sse-disconnect-reconnect.json),
  [event-types-observed.json](fixtures/event-types-observed.json),
  [experimental-log-synced.json](fixtures/experimental-log-synced.json)
- Interrupt and restart:
  [interrupt-events.json](fixtures/interrupt-events.json),
  [restart-reconcile.json](fixtures/restart-reconcile.json)
- Permissions and saved rules:
  [permission-asked-shell.json](fixtures/permission-asked-shell.json),
  [permission-replied-once.json](fixtures/permission-replied-once.json),
  [permission-replied-always.json](fixtures/permission-replied-always.json),
  [permission-replied-reject.json](fixtures/permission-replied-reject.json),
  [permission-shell-list.json](fixtures/permission-shell-list.json),
  [permission-saved-list.json](fixtures/permission-saved-list.json),
  [permission-two-pending-reject-sequence.json](fixtures/permission-two-pending-reject-sequence.json)
- Code Mode and agent policies:
  [permission-asked-opencode-api.json](fixtures/permission-asked-opencode-api.json),
  [permission-asked-external-directory.json](fixtures/permission-asked-external-directory.json),
  [codemode-opencode-api-results.json](fixtures/codemode-opencode-api-results.json),
  [agent-policies.json](fixtures/agent-policies.json)
- Forms:
  [form-created.json](fixtures/form-created.json),
  [form-detail-pending.json](fixtures/form-detail-pending.json),
  [form-replied.json](fixtures/form-replied.json),
  [form-cancelled.json](fixtures/form-cancelled.json)
- Mock provider and config:
  [mock-request-shape.json](fixtures/mock-request-shape.json),
  [opencode-config.mock.json](fixtures/opencode-config.mock.json)
