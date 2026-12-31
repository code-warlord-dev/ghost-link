# NEXT — GhostLink

Обновлено: 2026-12-31
Текущий main — `a0bdad6` (Issue #88, spike PR #90). Issue #87 (PR #89, `e8be5f4`) и Issue #88
(PR #90, `a0bdad6`) смержены. Issue #87 добавил read-only `scripts/health-check.py` и отчёт
`docs/isolation/2026-12-31-hybrid-health-check.md`: на целевом хосте owner read-only проверка
прошла 5/5 PASS (exit 0), privileged read-only DB check из local admin контекста прошёл
(`mode=ro`, exit 0): schema 9, `quick_check` ok, `clean_shutdown` consistent, active runs 0,
outbox pending/sending 0, attachment metadata rows 1 / base64-data URL patterns 0; без записи в БД
и изменений host state. Issue #88 (spike PR #90) опубликовал отчёт
`docs/spikes/2026-12-31-opencode-media-attachments/README.md` и 15 санитизированных фикстур:
OpenCode 2.7.0 принимает упорядоченный `files` (до 50 файлов в пробе, decoded limit 20 MiB),
не извлекает PDF и не доставляет audio из prompt `files`, а экспериментальный
`POST /api/experimental/generate/transcription` требует явно настроенной модели. Issue #91
(docs-only) добавил принятый **ADR-0006** (`docs/adr/0006-media-attachments-albums-pdf-voice.md`,
Accepted 2026-12-31) для albums/PDF/voice; следующий номер ADR — 0007. Деплой на целевом хосте
не менялся: release из main `4b5f4a1`/schema v9, Issue #33 live-verified, `opencode.service`
enabled+active (health 401), `ghost-linkd.service` disabled+inactive (hybrid manual), локальный
TUI bridge active. Phase 5 Cloudflare heartbeat остаётся optional/not implemented.

Ближайшие шаги (1–3):

1. **[Реализация] Реализовать media attachments отдельными атомарными PR в порядке albums → PDF
   → voice.** Каждый шаг — отдельный Issue/PR от main по ADR-0006 с security review и тестами,
   без смешивания тем и без изменения схемы SQLite (schema остаётся v9, health-check expected
   schema 9). **Albums:** `media_group_id` 1–10 изображений, 750 ms idle / 3 s max wait,
   детерминированный порядок, 10 MiB на изображение и 30 MiB total, `MAX_PROMPT_FILES` 8→10,
   ordered `files`, атомарная проверка/отказ, captions/fallback, stale/busy/queued только safe
   metadata, `attachment_json` v2 list с обратной совместимостью к v9 object. **PDF:** одиночный
   `application/pdf`, `%PDF-` magic, локальный `pdftotext` с fixed argv/без shell, 10 s timeout,
   первые 100 страниц, 100 000 chars + truncation marker, static refusals для
   encrypted/unreadable/empty/nonzero, `poppler-utils` deployment check, raw pass-through
   отклонён. **Voice:** только Telegram `voice` (Ogg/Opus, `OggS`+`OpusHead`, 1–300 s, 10 MiB),
   явный `[voice] transcription_model`, location-scoped проверка модели с `audio` capability,
   экспериментальный `POST /api/experimental/generate/transcription`, transcript ≤20 000 chars
   transient и не в SQLite/logs/Debug, отказы без prompt/run/retry.
   Обобщить инвариант I13 на все media attachments и добавить I14 для voice transcription в
   `docs/security.md` вместе с соответствующими тестами. **Готово, когда:** все три PR
   смержены с зелёным CI, тестами и security review, I13/I14 и docs обновлены, schema v9
   сохранена.

2. **[Bridge / деплой] После merge PR выполнить local bridge parity и финальный
   deploy/live verification.** Отслеживать parity локального TUI bridge владельца (вне
   репозитория) для albums/PDF/voice как операционный follow-up; на целевом хосте проверить
   наличие/работу `poppler-utils` (`pdftotext`) в условиях hardening, задеплоить новые release
   после merge и выполнить live-проверки с синтетическими media, а voice включать в production
   config только после явного opt-in и успешной live verification с реальной audio-capable/
   transcription моделью. Использовать `scripts/health-check.py` (owner и privileged read-only
   DB checks, только `mode=ro`) для post-change проверок без ослабления hardening и без
   секретов/реальных ID/содержимого. **Готово, когда:** parity bridge отслежен/проверен,
   `poppler-utils` проверен, release задеплоен, live verification и health checks
   задокументированы, voice не включён без opt-in и live verification.

3. **[Optional / scope] Сохранять Phase 5 optional/not implemented и не расширять scope.**
   Phase 5 Cloudflare heartbeat остаётся optional и не реализован; mixed/PDF/voice albums,
   voice в albums, `audio`/music, video, OCR для сканированных PDF, raw PDF/audio prompt files,
   outbound bot PDF/voice/albums и прочие новые возможности остаются вне scope до отдельного
   Issue/ADR, security review и явного решения владельца. Политика `systemd-inhibit` остаётся
   принятым honest denial (узкое polkit-исключение — только с security review и live
   verification). **Готово, когда:** docs/STATE/NEXT/CHANGELOG согласованы, не содержат ложных
   обещаний реализованного, backlog/optional-пункты явно отделены, scope creep отсутствует.
