# NEXT — GhostLink

Обновлено: 2027-01-02
Текущий main — `f5d64a4`: смержены Issue #93 multi-image albums (PR #96, `1a1650f`),
Issue #94 single PDF documents (PR #97, `1ef394a`), Issue #95 opt-in voice messages
(PR #98, `f5d64a4`) — все по ADR-0006, schema v9 без миграции; также ранее смержены
ADR-0006, spike #88, health-check #87 и image attachments #33. Issue #100 (docs-only,
ветка `docs/100-bridge-ghostlinkd-session-guide`, base `f5d64a4`) добавляет русскоязычный
root-гайд `Мост_и_ghost-linkd.md` для владельца о локальном TUI-мосте, `ghost-linkd`,
hybrid single-poller режиме, проблеме `/projects` в мосте и выборе проектов/сессий/вкладок
OpenCode; обновлены STATE/NEXT/CHANGELOG; PR открывается, ожидает 5 зелёных CI и ревью,
merge не выполнен; код/config/units/scripts/host не меняются. Локальный TUI bridge parity
(albums/PDF/voice) выполнен оперативно вне репозитория (Issue #99, без repo code changes).
Финальный deploy и live verification новых media на целевом хосте ещё не выполнены:
на хосте остаётся release из main `4b5f4a1` (Issue #33, schema v9), `opencode.service`
enabled+active, `ghost-linkd.service` disabled+inactive (hybrid manual), локальный TUI bridge
active по умолчанию; albums/PDF/voice daemon на хосте не задеплоены и не live-verified,
`poppler-utils` не устанавливался, production voice остаётся disabled. Phase 5 Cloudflare
heartbeat остаётся optional/not implemented.

Ближайшие шаги (1–3):

1. **[Deploy / live verification] Финальный deploy и live-проверки media-релиза.** Выкатить
   release из актуального main (с backups и обычными проверками) и выполнить синтетические
   live-проверки albums/PDF/voice; проверить `poppler-utils` под hardening
   (`sudo -u ghostlink pdftotext -v`, без автоустановки; missing -> static refusal); voice
   включать только после явного owner opt-in и обязательного live-verification gate с
   синтетическим Ogg/Opus (audio-capable model в location-scoped каталоге, экспериментальная
   транскрибация, transcript как text-only prompt без files/команд, zero transcript/audio/
   base64/file_id в logs/SQLite); production voice остаётся disabled до прохождения gate.

2. **[Health / state] Проверить hybrid-режим и зафиксировать фактические результаты.**
   После deploy прогнать read-only `scripts/health-check.py` (owner-режим; при необходимости
   `sudo python3 scripts/health-check.py --skip-bridge --db /var/lib/ghostlink/ghost-link.db`
   с `mode=ro`), убедиться в single-poller состоянии, `opencode.service` enabled+active,
   `ghost-linkd.service` disabled+inactive после ручного окна и возвращённом active локальном
   мосте; обновить STATE/NEXT/CHANGELOG фактическими результатами без секретов/реальных ID.

3. **[Follow-ups] Дальнейшие улучшения — только через отдельные Issue/ADR/security review.**
   Идеи из гайда (маршрутизация команд в мосте, единый поллер с локальной TUI интеграцией,
   active-tab discovery, несколько ботов, алиасы сессий, outbound bot media и т.п.) сейчас
   не реализованы; optional Phase 5 Cloudflare heartbeat остаётся optional/not implemented;
   не смешивать их с эксплуатацией и не ослаблять инварианты безопасности.
