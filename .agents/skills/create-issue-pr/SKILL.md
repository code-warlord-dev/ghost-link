---
name: create-issue-pr
description: >-
  Проводит задачу GhostLink через полный цикл GitHub: Issue, ветка от main,
  коммиты по Conventional Commits, PR по шаблону, зелёный CI и squash merge
  после ревью. Использовать перед началом любой работы и при открытии PR.
---

# Create Issue and PR

## Когда использовать

- Начинается реализация атомарной задачи.
- Нужно открыть PR по готовому результату субагента.
- PR получил замечания и требует исправлений в той же ветке.

## Предусловия

- Прочитаны `STATE.md`, `NEXT.md` и `docs/security.md`.
- Задача атомарная; если нет — сначала примени `plan-task`.
- Есть доступ к `gh` с правами на репозиторий `code-warlord-dev/ghost-link`.
- Рабочее дерево чистое; незакоммиченные чужие изменения не трогаем.

## Процедура

1. **Проверь существующий Issue.** Поиск: `gh issue list --state open --search "<тема>"`.
   Если подходящего Issue нет, создай его по шаблону (Task, Bug report или Feature request).
   Публичный текст Issue — на английском, без секретов и реальных пользовательских данных.
2. **Создай ветку от свежего `main`.**

   ```bash
   git switch main
   git pull --ff-only origin main
   git switch -c <type>/<issue>-<slug>
   ```

   Например: `feat/42-private-chat-filter`. Тип совпадает с типом будущего PR.
3. **Делегируй изменения субагенту в background-режиме.** Сам оркестратор файлы не правит.
   В задании субагенту укажи Issue, критерии приёмки, ограничения безопасности и обязательные
   проверки.
4. **Проверь результат через `review-result`.** Не принимай PR, пока вердикт не «принято».
   При отклонении верни задачу субагенту с конкретными замечаниями.
5. **Обнови документацию и состояние** в той же ветке (через субагента): публичные документы — на
   английском, `STATE.md` / `NEXT.md` — на русском, `CHANGELOG.md` — на английском. Для значимого
   шага используй `update-state`.
6. **Проверь локально.**

   ```bash
   ./scripts/check-repo.sh
   python3 scripts/check-config.py
   ./scripts/check-pr-title.sh "<type>(<scope>): <summary>"
   npx --yes markdownlint-cli2@0.25.0
   ```

   Rust-проверки обязательны:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
   cargo test --workspace --all-features --locked
   cargo deny check
   ```

7. **Закоммить и отправь ветку.** Коммиты — по Conventional Commits, со ссылкой на Issue.
   Хук `.githooks/pre-commit` не обходи через `--no-verify`.

   ```bash
   git push -u origin HEAD
   ```

8. **Открой PR по шаблону.** Заголовок PR — Conventional Commit (он станет squash-коммитом в
   `main`), тело заполни по `.github/PULL_REQUEST_TEMPLATE.md`, укажи `Closes #<issue>`.

   ```bash
   gh pr create --base main --title "<type>(<scope>): <summary>" --body-file /tmp/opencode/pr-body.md
   ```

9. **Дождись CI.** Обязательные проверки: `Repository hygiene`, `Markdown lint`, `Secret scan`,
   `PR title`, `Rust checks`. Смотри `gh pr checks <N> --watch`. При падении исправляй в той же
   ветке; не отключай и не обходи проверки.
10. **Merge только после ревью и апрува.** Для внешних и Dependabot PR ревью проводит мейнтейнер;
    для агентских — оркестратор фиксирует вердикт `review-result`. После этого:

    ```bash
    gh pr merge <N> --squash --delete-branch
    ```

11. **Закрой цикл.** Убедись, что Issue закрыт (`Closes #N`), ветка удалена, `STATE.md` / `NEXT.md`
    / `CHANGELOG.md` отражают результат, и сообщи пользователю ссылки и следующий шаг.

## Запреты

- Никаких коммитов и push напрямую в `main`, никакого force-push в `main` или защищённые теги.
- Не отключать CI, не использовать `--no-verify`, не менять ruleset для обхода проверок.
- Не смешивать в одном PR несколько несвязанных задач.
- Не коммитить секреты, `.env`, реальные токены, ID пользователей, содержимое переписки и файлы БД.
- Не выполнять merge при красном CI, конфликтах или неразрешённых тредах ревью.

## Результат

Оркестратор сообщает пользователю: ссылку на Issue, ссылку на PR, статус обязательных проверок,
вердикт ревью и следующий шаг. После merge — ссылку на squash-коммит и обновлённое состояние.
