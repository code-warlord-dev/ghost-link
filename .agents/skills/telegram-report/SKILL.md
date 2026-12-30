---
name: telegram-report
description: >-
  Зеркалирует отчёты оркестратора из TUI в Telegram-бот параллельно с ответом
  пользователю. Использовать после каждого ответа пользователю в TUI, если он явно
  не попросил не отправлять отчёт в Telegram.
---

# Telegram Report

## Когда использовать

- **После каждого ответа пользователю в TUI** отправь краткий отчёт в Telegram-бот параллельно
  с ответом в TUI, чтобы владелец видел ход работы в обоих каналах.
- Если пользователь явно попросил не отправлять отчёт в Telegram — не отправляй.
- На значимых промежуточных этапах (CI зелёный, PR открыт, субагент вернул результат) можно
  отправить отдельный краткий отчёт, но не дублируй одно и то же сообщение несколько раз.

## Типы и баннеры

| Категория | Подтипы | Баннер | По умолчанию |
| --- | --- | --- | --- |
| `trace` | `ack`, `note`, `step`, `progress`, `debug` | `trace.step.webp` | silent |
| `status` | `plan`, `session`, `service`, `control` | `status.session.webp` | silent |
| `report` | `answer`/`result`/`summary`/`artifact`; `milestone` | `report.result.webp`; `report.milestone.webp` | audible |
| `question` | `choice`/`input`/`clarify`; `confirm` | `question.choice.webp`; `question.confirm.webp` | audible |
| `warning` | `soft`/`retry`; `action` | `warning.soft.webp`; `warning.action.webp` | audible |
| `error` | `tool`/`run`/`system`/`blocked` | `error.tool.webp` | audible |
| `security` | `permission`/`alert`/`blocked` | `security.alert.webp` | audible |

Голые категории используют defaults: `trace` → `trace.step`, `status` → `status.session`,
`report` → `report.summary` (`report.result.webp`), `question` → `question.choice`,
`warning` → `warning.action`, `error` → `error.tool`, `security` → `security.alert`.
`--type` по умолчанию `report.summary`, `--priority` — `P2` (`P0`–`P4`). `trace` и `status`
отправляются с `disable_notification=true`, остальные слышимо; отменить политику можно
взаимоисключающими `--silent` или `--loud`.

## Процедура

1. Собери короткий отчёт на русском: текущий этап или задача, Issue/PR, что сделано или
   изменено, доказательства (тесты, проверки, статус CI), ссылки и следующий шаг. При проверке
   результата явно укажи «принято» или «отклонено + почему».
2. Тело отчёта — Telegram HTML с поддерживаемыми тегами (`b`, `strong`, `i`, `em`, `u`, `ins`,
   `s`, `strike`, `del`, `code`, `pre`, `a`, `blockquote`, `tg-spoiler`, `span`, `tg-emoji`).
   **Не пиши header вручную**: скрипт сам добавляет первой строкой
   `<code>[CATEGORY · type.subtype]</code> · Pn` с нормализованным подтипом. Для литерального
   текста с `<`, `>`, `&` используй `--plain`: скрипт HTML-экранирует его.
3. Отправь отчёт через helper-скрипт из корня репозитория. Он сам читает локальные secret-файлы
   агента и не печатает токен, chat ID, URL запроса или тело ответа:

   ```bash
   python3 scripts/telegram-report.py --type report.result --priority P1 <<'EOF'
   <b>Этап:</b> Phase 2.3b.
   Что сделано: обновлены адаптер и тесты.
   Проверки: cargo test зелёный, CI в процессе.
   Ссылки: PR #24.
   Следующий шаг: review-result и merge.
   EOF
   ```

   Можно передать текст аргументом или через `printf`, а для обычного текста добавить `--plain`:

   ```bash
   printf '%s\n' 'PR #24: A & B <ok>. Следующий шаг: merge.' \
     | python3 scripts/telegram-report.py --plain --type report.result
   ```

4. Скрипт отправляет оптимизированный WebP-баннер через multipart `sendPhoto` с HTML-caption:
   первая строка header плюс первая часть тела (до 1000 UTF-16 code units raw HTML, лимит Telegram
   1024). Остальное тело уходит через `sendMessage` JSON с `parse_mode=HTML` чанками до 4000
   UTF-16 code units (лимит Telegram 4096); длинные отчёты режутся по абзацам/строкам/пробелам,
   теги и сущности не разрываются, открытые теги закрываются и переоткрываются в следующем
   чанке. Если всё помещается в caption — отправляется только `sendPhoto`. Флаг `--no-banner`
   отключает фото и отправляет header+тело только `sendMessage`-чанками.
5. Для проверки конфигурации и плана без реальной отправки используй
   `python3 scripts/telegram-report.py --dry-run` с теми же флагами и текстом на stdin/аргументом.
   Он валидирует конфиг и печатает `type`, `card`, `banner`, `priority`, `silent`/`notify`,
   число сообщений и UTF-16 длины чанков, не раскрывая секреты.
6. Убедись, что команда завершилась с кодом 0 и вывела `sent N message(s)`. При ошибке
   (`error: ...`, `telegram http error: ...`, `telegram response error: ...`,
   `network error: ...`) не повторяй отправку бесконечно и не выводи секреты: коротко отметь в
   ответе TUI, что отчёт в Telegram не отправлен, и продолжи основную работу.
7. Если helper-скрипт недоступен, оркестратор может выполнить эквивалентный локальный вызов
   Bot API `sendPhoto`/`sendMessage` с чтением тех же локальных secret-файлов. Токен и chat ID
   при этом нельзя печатать, логировать или подставлять в публичные команды и отчёты; сообщение
   так же делится на части с запасом под лимит Telegram.

## Безопасность и ограничения

- В отчёт нельзя включать секреты, токены, пароли, реальные числовые ID пользователей и чатов,
  содержимое переписки, содержимое root-only файлов, `.env` и сырые логи. Пиши только
  обезличенные статусы, имена проверок, ссылки и следующий шаг.
- Отчёты исходящие: скилл не читает входящие сообщения Telegram и не отвечает пользователям в
  чате.
- Никогда не проси пользователя присылать токен или chat ID в чат и не копируй секреты в Issue,
  PR, коммиты, документацию или сообщения.
- Если отправка не удалась, основная работа в TUI не блокируется и не отменяется; факт сбоя
  фиксируется в ответе пользователю.

## Критерий завершения

Ответ пользователю в TUI отправлен, краткий безопасный отчёт передан в Telegram-бот (или явно
отмечен сбой отправки без раскрытия секретов), следующая задача или шаг названы.
