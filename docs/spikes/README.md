# API spikes

This directory stores time-boxed research from Phase 0 and later API investigations. A spike answers
a question; it is not production code.

## Published spikes

| Date | Spike | Summary |
| --- | --- | --- |
| 2026-12-29 | [OpenCode 2.7.0 API](./2026-12-29-opencode-v2.7.0-api/README.md) | Auth/JSON health, sessions/prompts, SSE, permissions including Code Mode, forms, interrupt, and restart; 36 sanitized fixtures. |
| 2026-12-31 | [OpenCode 2.7.0 media attachments](./2026-12-31-opencode-media-attachments/README.md) | Prompt file schema, multi-image albums/order, PDF pass-through vs error, audio rejection and experimental transcription, 20 MiB decoded limit and validation quirks; 15 sanitized fixtures. |

## Naming

```text
docs/spikes/YYYY-MM-DD-<topic>/
├── README.md        # question, versions, commands, observations, decision
└── fixtures/        # sanitized JSON / SSE samples (optional)
```

## Rules

- Use a **test repository**, test bot, and test OpenCode server. Never point a spike at real projects,
  production tokens, or private conversations.
- Record the exact OpenCode version, OS, date, and endpoint under test.
- Sanitize fixtures: remove tokens, passwords, cookies, authorization headers, session titles,
  prompts, paths containing a username, and any personal data. Replace identifiers with stable
  placeholders such as `session_test_1`.
- Health checks must verify a JSON body; an HTML response with status 200 is not healthy.
- Prefer `curl` transcripts and small raw bodies over screenshots.
- End every spike with a clear conclusion: what was verified, what remains unknown, and which
  ADR/issue follows.

See the `api-spike` skill in [`.agents/skills/api-spike/SKILL.md`](../../.agents/skills/api-spike/SKILL.md)
for the full checklist.
