# NEXT — GhostLink

Обновлено: 2026-12-31
Текущий main — `1ef394a`: смержены Issue #94 (single PDF documents, PR #97), Issue #93
(multi-image albums, PR #96, `1a1650f`), Issue #87 (health-check, PR #89, `e8be5f4`),
Issue #88 (spike, PR #90, `a0bdad6`) и Issue #91 (ADR-0006, PR #92, `8158e6f`; следующий
номер ADR — 0007). Issue #95 (`feat/95-voice-messages`) реализует opt-in voice messages по
ADR-0006 в config/core/tg/store/opencode/daemon: `[voice] transcription_model` (disabled by
default), location-scoped проверка audio-capable chat/transcription модели, Ogg/Opus 10 MiB /
1–300 s / `OggS`+`OpusHead`, single-attempt экспериментальная транскрибация, transient
transcript ≤20 000 chars (не SQLite/logs/Debug), static отказы/no retry, schema v9 без
миграции (`attachment_json` v2 kind `voice`), тесты и документацию; PR открывается, ожидает
5 зелёных CI и ревью, merge не выполнен. Голос **не** live-verified и production не enabled.
Деплой на целевом хосте не менялся: release из main `4b5f4a1` (schema v9, Issue #33
live-verified), `opencode.service` enabled+active, `ghost-linkd.service` disabled+inactive
(hybrid manual), локальный TUI bridge active; PDF/voice на хосте не деплоились и не
live-verified, `poppler-utils` не устанавливался. Phase 5 Cloudflare heartbeat остаётся
optional/not implemented.

Ближайшие шаги (1–3):

1. **[Merge] Завершить Issue #95 (opt-in voice messages).** Дождаться всех 5 зелёных CI checks
   и ревью/security review (I13/I14), затем squash merge PR в main; после merge обновить
   STATE/NEXT/CHANGELOG и зафиксировать новый main. Не смешивать с deploy/bridge.

2. **[Bridge] Local bridge parity для media (albums/PDF/voice).** Внешний локальный TUI
   bridge владельца синхронизировать с новыми media-путями после merge (albums/PDF/voice) без
   расширения scope этого репозитория и без ослабления single-poller/hybrid правил.

3. **[Deploy / live verification] Финальный deploy и live-проверки после merge.** Проверить
   `poppler-utils` под hardening (`sudo -u ghostlink pdftotext -v`, без автоустановки; missing
   -> static refusal), задеплоить новые release, выполнить live-проверки с синтетическими
   media; voice включать только после явного owner opt-in и обязательного live-verification
   gate с синтетическим Ogg/Opus аудио (audio-capable model в location-scoped каталоге,
   экспериментальный transcription endpoint, transcript как text-only prompt без files/команд,
   zero transcript/audio/base64/file_id-in-logs в SQLite/journal); `opencode-go/mimo-v2.6-flash`
   упоминается только как пример для проверки, не как включённая настройка. Использовать
   `scripts/health-check.py` (read-only `mode=ro`) без ослабления hardening и без секретов/
   реальных ID/содержимого; production voice остаётся disabled до прохождения gate.
