# Message-type banner assets

Ten banner cards for GhostLink message categories, cropped from the owner-provided banner sheet.
Each card is saved as an optimized RGBA WebP on a uniform transparent canvas:

- Dimensions: `1378x208` px (all ten files)
- Card artwork: tight crop of the source card, centered with transparent padding, rounded-rectangle
  alpha mask radius `25.5` px, anti-aliased corners
- Encoding: WebP lossy, quality `84`, method `6`, alpha quality `100`, metadata stripped
- No raw source sheet is included in the repository

## Banner mapping

| File | Category | Subtype | Sheet label |
| --- | --- | --- | --- |
| `trace.step.webp` | Trace | `trace.step` | `[TRACE · trace.step]` |
| `status.session.webp` | Status | `status.session` | `[STATUS · status.session]` |
| `report.result.webp` | Report | `report.result` | `[REPORT · report.result]` |
| `report.milestone.webp` | Report | `report.milestone` | `[REPORT · report.milestone]` |
| `question.choice.webp` | Question | `question.choice` | `[QUESTION · question.choice]` |
| `question.confirm.webp` | Question | `question.confirm` | `[QUESTION · question.confirm]` |
| `warning.soft.webp` | Warning | `warning.soft` | `[WARNING · warning.soft]` |
| `warning.action.webp` | Warning | `warning.action` | `[WARNING · warning.action]` |
| `error.tool.webp` | Error | `error.tool` | `[ERROR · error.tool]` |
| `security.alert.webp` | Security | `security.alert` | `[SECURITY · security.alert]` |

`scripts/telegram-report.py` uses this mapping for `--type` categories and subtypes, including the
bare-category defaults (for example `report` → `report.summary` → `report.result.webp`), and
attaches the selected card to outgoing Telegram reports.

## Dimensions and sizes

All files decode to `1378x208` pixels in `RGBA` mode, with fully transparent corners and an opaque
card interior. Raw RGBA frames are `1,146,496` bytes each; the compressed WebP files are 17.5–26.0
KiB each (207.8 KiB total).
