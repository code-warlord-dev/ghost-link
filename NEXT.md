# NEXT — GhostLink

Обновлено: 2026-12-31
Текущий main — `1a1650f`: смержены Issue #93 (multi-image albums, PR #96), Issue #87
(health-check, PR #89, `e8be5f4`), Issue #88 (spike, PR #90, `a0bdad6`) и Issue #91 (ADR-0006,
PR #92, `8158e6f`; следующий номер ADR — 0007). Issue #94 (`feat/94-pdf-documents`) реализует
single PDF documents по ADR-0006 в core/tg/store/daemon, schema v9 без миграции
(`attachment_json` v2 list с kind `pdf`, legacy image decode), bounded локальный `pdftotext`
(fixed argv/no shell/10 s/100 pages/100 000 chars/0600 temp cleanup), тесты и документацию;
PR открывается, ожидает 5 зелёных CI и ревью, merge не выполнен. Деплой на целевом хосте не
менялся: release из main `4b5f4a1` (schema v9, Issue #33 live-verified), `opencode.service`
enabled+active, `ghost-linkd.service` disabled+inactive (hybrid manual), локальный TUI bridge
active; PDF на хосте не деплоился/live-verified, `poppler-utils` не устанавливался. Phase 5
Cloudflare heartbeat остаётся optional/not implemented.

Ближайшие шаги (1–3):

1. **[Merge] Завершить Issue #94 (single PDF documents).** Дождаться всех 5 зелёных CI checks и
   ревью/security review, затем squash merge PR в main; после merge обновить STATE/NEXT/CHANGELOG
   и зафиксировать новый main. Не смешивать с voice/deploy.

2. **[Реализация] Реализовать Voice отдельным атомарным Issue/PR по ADR-0006.** Только Telegram
   `voice` (Ogg/Opus, `OggS`+`OpusHead`, 1–300 s, 10 MiB), явный `[voice] transcription_model`,
   location-scoped проверка audio-capable chat/transcription модели, экспериментальный
   `POST /api/experimental/generate/transcription`, transient transcript ≤20 000 chars (не в
   SQLite/logs/Debug), static отказы без prompt/run/retry, invariant I14. Обновить I13/I14 и docs
   вместе с тестами и security review. `audio`/video/OCR/raw PDF/voice в альбомах вне scope.

3. **[Bridge / деплой] После merge media PR выполнить local bridge parity и финальный
   deploy/live verification.** Проверить наличие/работу `poppler-utils` под hardening
   (`sudo -u ghostlink pdftotext -v`, без автоустановки; missing -> static refusal), задеплоить
   новые release после merge, выполнить live-проверки с синтетическими media (PDF/voice — только
   после проверки зависимостей и явного opt-in voice), использовать `scripts/health-check.py`
   (read-only `mode=ro`) без ослабления hardening и без секретов/реальных ID/содержимого.
