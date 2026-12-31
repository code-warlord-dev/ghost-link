# NEXT — GhostLink

Обновлено: 2026-12-31
Текущий main — `8158e6f`: смержены Issue #87 (health-check, PR #89, `e8be5f4`), Issue #88
(spike, PR #90, `a0bdad6`) и Issue #91 (ADR-0006, PR #92, `8158e6f`; следующий номер ADR — 0007).
Issue #93 (`feat/93-multi-image-albums`) реализует multi-image albums по ADR-0006 в
core/tg/store/opencode/daemon, schema v9 без миграции (`attachment_json` v2 list с legacy
decode), тесты и документацию; PR открывается, ожидает 5 зелёных CI и ревью, merge не выполнен.
Деплой на целевом хосте не менялся: release из main `4b5f4a1` (schema v9, Issue #33
live-verified), `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive
(hybrid manual), локальный TUI bridge active. Phase 5 Cloudflare heartbeat остаётся
optional/not implemented.

Ближайшие шаги (1–3):

1. **[Merge] Завершить Issue #93 (multi-image albums).** Дождаться всех 5 зелёных CI checks и
   ревью/security review, затем squash merge PR в main; после merge обновить STATE/NEXT/CHANGELOG
   и зафиксировать новый main. Не смешивать с PDF/voice/deploy.

2. **[Реализация] Реализовать оставшиеся media attachments отдельными атомарными Issue/PR по
   ADR-0006 в порядке PDF → voice.** **PDF:** только одиночный `application/pdf`, `%PDF-` magic,
   локальный `pdftotext` (fixed argv, без shell, 10 s timeout, первые 100 страниц, 100 000 chars
   + truncation marker), static refusals для encrypted/unreadable/empty/non-zero, `poppler-utils`
   deployment check, raw pass-through отклонён, stale/busy/queued только safe metadata, без
   изменения schema v9. **Voice:** только Telegram `voice` (Ogg/Opus, `OggS`+`OpusHead`, 1–300 s,
   10 MiB), явный `[voice] transcription_model`, location-scoped проверка audio-capable модели,
   экспериментальный `POST /api/experimental/generate/transcription`, transient transcript
   ≤20 000 chars (не в SQLite/logs/Debug), static отказы без prompt/run/retry, invariant I14.
   Обновить I13/I14 и docs вместе с тестами и security review.

3. **[Bridge / деплой] После merge media PR выполнить local bridge parity и финальный
   deploy/live verification.** Проверить наличие/работу `poppler-utils` под hardening, задеплоить
   новые release после merge, выполнить live-проверки с синтетическими media (альбомы/PDF/voice
   только с явным opt-in и успешной live verification), использовать `scripts/health-check.py`
   (read-only `mode=ro`) без ослабления hardening и без секретов/реальных ID/содержимого.
   mixed/PDF/voice albums, voice в albums, `audio`/video/OCR, outbound bot media и Phase 5
   остаются вне scope до отдельного Issue/ADR и явного решения владельца.
