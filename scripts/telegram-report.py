#!/usr/bin/env python3
"""Send an HTML orchestrator report with a category banner to Telegram.

Configuration comes from local agent-only secret files or environment overrides:
  GHOSTLINK_TELEGRAM_TOKEN_FILE  path to the bot token file
  GHOSTLINK_REPORT_CHAT_ID       numeric chat ID (overrides the chat ID file)
  GHOSTLINK_REPORT_CHAT_ID_FILE  path to the chat ID file
  GHOSTLINK_TELEGRAM_API_BASE    Bot API base URL

By default the message body is Telegram HTML. The script prepends a generated
``<code>[CATEGORY · type.subtype]</code> · Pn`` header, uploads the mapped WebP
banner from ``assets/banners/`` with ``sendPhoto`` and puts the header plus the
first body portion in the HTML caption. Remaining HTML-safe chunks are sent with
``sendMessage``. Use ``--plain`` to HTML-escape literal text input, ``--no-banner``
to send only HTML messages, and ``--dry-run`` to validate and print the plan.

The script never prints or logs the token, chat ID value, request URL, or response body.
"""

import argparse
import html
import http.client
import json
import os
import re
import secrets
import sys
import urllib.error
import urllib.request
from dataclasses import dataclass, field, replace
from pathlib import Path
from urllib.parse import urlsplit

MAX_CAPTION_UTF16 = 1000
MAX_MESSAGE_UTF16 = 4000
REQUEST_TIMEOUT_SECONDS = 20
DEFAULT_API_BASE = "https://api.telegram.org"
DEFAULT_TOKEN_FILE = "~/.secrets/ghostlink_telegram_bot_token"
DEFAULT_CHAT_ID_FILE = "~/.secrets/ghostlink_owner_id"
TOKEN_FILE_ENV = "GHOSTLINK_TELEGRAM_TOKEN_FILE"
CHAT_ID_ENV = "GHOSTLINK_REPORT_CHAT_ID"
CHAT_ID_FILE_ENV = "GHOSTLINK_REPORT_CHAT_ID_FILE"
API_BASE_ENV = "GHOSTLINK_TELEGRAM_API_BASE"
INTEGER_PATTERN = re.compile(r"[+-]?[0-9]+")
DEFAULT_MESSAGE_TYPE = "report.summary"
DEFAULT_PRIORITY = "P2"
REPO_ROOT = Path(__file__).resolve().parent.parent
BANNER_DIR = REPO_ROOT / "assets" / "banners"

CATEGORY_DEFAULTS = {
    "trace": "trace.step",
    "status": "status.session",
    "report": "report.summary",
    "question": "question.choice",
    "warning": "warning.action",
    "error": "error.tool",
    "security": "security.alert",
}

SUBTYPE_TO_CARD = {
    "trace.ack": "trace.step",
    "trace.note": "trace.step",
    "trace.step": "trace.step",
    "trace.progress": "trace.step",
    "trace.debug": "trace.step",
    "status.plan": "status.session",
    "status.session": "status.session",
    "status.service": "status.session",
    "status.control": "status.session",
    "report.answer": "report.result",
    "report.result": "report.result",
    "report.summary": "report.result",
    "report.artifact": "report.result",
    "report.milestone": "report.milestone",
    "question.choice": "question.choice",
    "question.input": "question.choice",
    "question.clarify": "question.choice",
    "question.confirm": "question.confirm",
    "warning.soft": "warning.soft",
    "warning.retry": "warning.soft",
    "warning.action": "warning.action",
    "error.tool": "error.tool",
    "error.run": "error.tool",
    "error.system": "error.tool",
    "error.blocked": "error.tool",
    "security.permission": "security.alert",
    "security.alert": "security.alert",
    "security.blocked": "security.alert",
}

SILENT_CATEGORIES = frozenset({"trace", "status"})
VALID_PRIORITIES = ("P0", "P1", "P2", "P3", "P4")
ALLOWED_TAGS = frozenset(
    {
        "b",
        "strong",
        "i",
        "em",
        "u",
        "ins",
        "s",
        "strike",
        "del",
        "code",
        "pre",
        "a",
        "blockquote",
        "tg-spoiler",
        "span",
        "tg-emoji",
    }
)
TAG_NAME_PATTERN = re.compile(r"[A-Za-z][A-Za-z0-9-]*")
CLOSE_TAG_PATTERN = re.compile(r"</([A-Za-z][A-Za-z0-9-]*)>")
ENTITY_PATTERN = re.compile(
    r"&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z][A-Za-z0-9]*);"
)


class ReportError(Exception):
    """Base class for errors whose message is safe to print."""


class ConfigError(ReportError):
    """Configuration or input error; never contains secret values."""


class DeliveryError(ReportError):
    """Sanitized Telegram delivery error."""


@dataclass(frozen=True)
class Config:
    token: str = field(repr=False)
    chat_id: int = field(repr=False)
    api_base: str


@dataclass(frozen=True)
class MessageType:
    category: str
    subtype: str
    card: str

    @property
    def banner_filename(self) -> str:
        return f"{self.card}.webp"


@dataclass(frozen=True)
class HtmlAtom:
    kind: str
    raw: str
    name: str | None = None


@dataclass(frozen=True)
class ReportPlan:
    message_type: MessageType
    priority: str
    silent: bool
    header: str
    messages: tuple[str, ...]
    banner_filename: str | None = None
    banner_bytes: bytes | None = field(default=None, repr=False)


def _path_from_env(env_name: str, default: str) -> Path:
    value = os.environ.get(env_name)
    if value is None:
        value = default
    value = value.strip()
    if not value:
        raise ConfigError(f"{env_name} is empty")
    return Path(value).expanduser()


def _read_secret_file(path: Path, kind: str) -> str:
    try:
        return path.read_text(encoding="utf-8").strip()
    except FileNotFoundError:
        raise ConfigError(f"{kind} file not found: {path}") from None
    except PermissionError:
        raise ConfigError(f"{kind} file not readable: {path}") from None
    except IsADirectoryError:
        raise ConfigError(f"{kind} file is not a regular file: {path}") from None
    except UnicodeDecodeError:
        raise ConfigError(f"{kind} file is not valid UTF-8: {path}") from None
    except OSError as exc:
        raise ConfigError(
            f"cannot read {kind} file: {path} ({type(exc).__name__})"
        ) from None


def load_token() -> str:
    path = _path_from_env(TOKEN_FILE_ENV, DEFAULT_TOKEN_FILE)
    token = _read_secret_file(path, "token")
    if not token:
        raise ConfigError(f"token file is empty: {path}")
    return token


def load_chat_id() -> int:
    env_value = os.environ.get(CHAT_ID_ENV)
    if env_value is not None:
        value = env_value.strip()
        if not INTEGER_PATTERN.fullmatch(value):
            raise ConfigError(f"{CHAT_ID_ENV} must be an integer chat ID")
        return int(value, 10)

    path = _path_from_env(CHAT_ID_FILE_ENV, DEFAULT_CHAT_ID_FILE)
    value = _read_secret_file(path, "chat ID")
    if not value:
        raise ConfigError(f"chat ID file is empty: {path}")
    if not INTEGER_PATTERN.fullmatch(value):
        raise ConfigError(f"chat ID file must contain an integer: {path}")
    return int(value, 10)


def load_api_base() -> str:
    base = os.environ.get(API_BASE_ENV, DEFAULT_API_BASE).strip()
    if not base:
        raise ConfigError(f"{API_BASE_ENV} is empty")
    parsed = urlsplit(base)
    if (
        parsed.scheme not in {"http", "https"}
        or not parsed.netloc
        or parsed.query
        or parsed.fragment
    ):
        raise ConfigError(f"{API_BASE_ENV} must be an http(s) URL without query or fragment")
    return base.rstrip("/")


def load_config() -> Config:
    token = load_token()
    chat_id = load_chat_id()
    api_base = load_api_base()
    return Config(token=token, chat_id=chat_id, api_base=api_base)


def resolve_message_type(raw: str) -> MessageType:
    value = raw.strip().lower()
    if not value:
        raise ConfigError("message type is empty")
    subtype = CATEGORY_DEFAULTS.get(value, value)
    card = SUBTYPE_TO_CARD.get(subtype)
    if card is None:
        raise ConfigError(
            "unknown message type; expected one of trace, status, report, question, "
            "warning, error, security or a supported category.subtype"
        )
    return MessageType(category=subtype.split(".", 1)[0], subtype=subtype, card=card)


def normalize_priority(raw: str) -> str:
    value = raw.strip().upper()
    if value not in VALID_PRIORITIES:
        raise ConfigError("priority must be one of P0, P1, P2, P3, P4")
    return value


def default_silent(category: str) -> bool:
    return category in SILENT_CATEGORIES


def build_header(message_type: MessageType, priority: str) -> str:
    return (
        f"<code>[{message_type.category.upper()} · {message_type.subtype}]</code> · {priority}"
    )


def utf16_length(text: str) -> int:
    return sum(2 if ord(char) > 0xFFFF else 1 for char in text)


def _parse_open_tag(text: str, start: int) -> tuple[int, str, str]:
    if start + 1 >= len(text) or not text[start + 1].isalpha():
        raise ConfigError("invalid HTML input: malformed tag")
    name_match = TAG_NAME_PATTERN.match(text, start + 1)
    if name_match is None:
        raise ConfigError("invalid HTML input: malformed tag")
    name = name_match.group(0).lower()
    if name not in ALLOWED_TAGS:
        raise ConfigError("invalid HTML input: unsupported tag")
    pos = name_match.end()
    if pos >= len(text) or text[pos] not in " \t\r\n>/":
        raise ConfigError("invalid HTML input: malformed tag")
    quote: str | None = None
    scan = pos
    while scan < len(text):
        char = text[scan]
        if quote is not None:
            if char == quote:
                quote = None
        else:
            if char in "\"'":
                quote = char
            elif char == "<":
                raise ConfigError("invalid HTML input: malformed tag")
            elif char == ">":
                inner = text[start + 1 : scan].rstrip()
                if inner.endswith("/"):
                    raise ConfigError("invalid HTML input: self-closing tags are not supported")
                return scan + 1, text[start : scan + 1], name
        scan += 1
    raise ConfigError("invalid HTML input: malformed tag")


def tokenize_html(text: str) -> list[HtmlAtom]:
    atoms: list[HtmlAtom] = []
    stack: list[str] = []
    pos = 0
    length = len(text)
    while pos < length:
        char = text[pos]
        if char == "<":
            if pos + 1 < length and text[pos + 1] == "/":
                match = CLOSE_TAG_PATTERN.match(text, pos)
                if match is None:
                    raise ConfigError("invalid HTML input: malformed closing tag")
                name = match.group(1).lower()
                if name not in ALLOWED_TAGS:
                    raise ConfigError("invalid HTML input: unsupported tag")
                if not stack or stack[-1] != name:
                    raise ConfigError("invalid HTML input: mismatched closing tag")
                stack.pop()
                atoms.append(HtmlAtom(kind="close", raw=match.group(0), name=name))
                pos = match.end()
            else:
                end, raw, name = _parse_open_tag(text, pos)
                stack.append(name)
                atoms.append(HtmlAtom(kind="open", raw=raw, name=name))
                pos = end
        elif char == "&":
            match = ENTITY_PATTERN.match(text, pos)
            if match is None:
                raise ConfigError("invalid HTML input: unescaped '&'")
            atoms.append(HtmlAtom(kind="entity", raw=match.group(0), name=None))
            pos = match.end()
        else:
            atoms.append(HtmlAtom(kind="char", raw=char, name=None))
            pos += 1
    if stack:
        raise ConfigError("invalid HTML input: unclosed tag")
    return atoms


def _closing_tags(stack: list[HtmlAtom]) -> str:
    return "".join(f"</{atom.name}>" for atom in reversed(stack))


def _split_html_atoms(
    atoms: list[HtmlAtom], first_limit: int, continuation_limit: int
) -> list[str]:
    chunks: list[str] = []
    pos = 0
    stack: list[HtmlAtom] = []
    chunk_index = 0
    while pos < len(atoms):
        limit = first_limit if chunk_index == 0 else continuation_limit
        prefix = "".join(atom.raw for atom in stack)
        prefix_len = utf16_length(prefix)
        if prefix_len >= limit:
            raise ConfigError("HTML message cannot be split within the Telegram limit")
        temp_stack = list(stack)
        consumed_len = 0
        closer_len = sum(utf16_length(f"</{atom.name}>") for atom in temp_stack)
        break_priority = 0
        newline_tail = 0
        has_content = False
        best: tuple[int, int, tuple[HtmlAtom, ...]] | None = None
        index = pos
        while index < len(atoms):
            atom = atoms[index]
            new_consumed_len = consumed_len + utf16_length(atom.raw)
            if atom.kind == "open":
                new_closer_len = closer_len + utf16_length(f"</{atom.name}>")
            elif atom.kind == "close":
                new_closer_len = closer_len - utf16_length(f"</{atom.name}>")
            else:
                new_closer_len = closer_len
            required = prefix_len + new_consumed_len + new_closer_len
            if required > limit:
                break

            consumed_len = new_consumed_len
            closer_len = new_closer_len
            if atom.kind == "open":
                temp_stack.append(atom)
            elif atom.kind == "close":
                temp_stack.pop()
            elif atom.kind == "entity":
                newline_tail = 0
                break_priority = 0
                has_content = True
            else:
                char = atom.raw
                if char == "\n":
                    newline_tail += 1
                    break_priority = 3 if newline_tail >= 2 else 2
                elif char.isspace():
                    if char != "\r":
                        newline_tail = 0
                    break_priority = 1
                else:
                    newline_tail = 0
                    break_priority = 0
                    has_content = True
            index += 1

            if index == len(atoms):
                best = (index, break_priority, tuple(temp_stack))
                continue
            if atoms[index].kind == "close":
                continue
            if atom.kind == "open":
                continue
            if not has_content:
                continue
            if best is None or break_priority >= best[1]:
                best = (index, break_priority, tuple(temp_stack))

        if best is None:
            raise ConfigError("HTML message cannot be split within the Telegram limit")
        best_index, _, best_stack = best
        chunk = (
            prefix
            + "".join(atom.raw for atom in atoms[pos:best_index])
            + _closing_tags(list(best_stack))
        )
        if not chunk or utf16_length(chunk) > limit:
            raise ConfigError("HTML message cannot be split within the Telegram limit")
        chunks.append(chunk)
        pos = best_index
        stack = list(best_stack)
        chunk_index += 1
    return chunks


def split_html_chunks(
    html_text: str,
    limit: int = MAX_MESSAGE_UTF16,
    *,
    first_limit: int | None = None,
) -> list[str]:
    """Split Telegram HTML into balanced chunks within UTF-16 limits.

    Chunks never break inside tags or entities, and open formatting tags are
    closed at the end of a chunk and reopened at the start of the next one.
    """
    if limit <= 0:
        raise ValueError("limit must be positive")
    first = limit if first_limit is None else first_limit
    if first <= 0:
        raise ValueError("first_limit must be positive")
    atoms = tokenize_html(html_text)
    if not atoms:
        return []
    return _split_html_atoms(atoms, first, limit)


def read_message(positional: list[str]) -> str:
    if positional:
        message = " ".join(positional)
    else:
        try:
            message = sys.stdin.read()
        except (OSError, UnicodeDecodeError):
            raise ConfigError("cannot read message from stdin") from None
    message = message.strip()
    if not message:
        raise ConfigError("message is empty")
    return message


def build_report_plan(
    message: str,
    *,
    message_type: MessageType,
    priority: str,
    silent: bool,
    plain: bool = False,
    no_banner: bool = False,
) -> ReportPlan:
    body_html = html.escape(message, quote=False) if plain else message
    header = build_header(message_type, priority)
    header_overhead = utf16_length(header) + 1
    if no_banner:
        first_budget = MAX_MESSAGE_UTF16 - header_overhead
        if first_budget <= 0:
            raise ConfigError("generated header exceeds the message limit")
        body_chunks = split_html_chunks(
            body_html, limit=MAX_MESSAGE_UTF16, first_limit=first_budget
        )
        if not body_chunks:
            raise ConfigError("message is empty")
        return ReportPlan(
            message_type=message_type,
            priority=priority,
            silent=silent,
            header=header,
            messages=(header + "\n" + body_chunks[0], *body_chunks[1:]),
            banner_filename=None,
        )

    first_budget = MAX_CAPTION_UTF16 - header_overhead
    if first_budget <= 0:
        raise ConfigError("generated header exceeds the caption limit")
    body_chunks = split_html_chunks(
        body_html, limit=MAX_MESSAGE_UTF16, first_limit=first_budget
    )
    if not body_chunks:
        raise ConfigError("message is empty")
    return ReportPlan(
        message_type=message_type,
        priority=priority,
        silent=silent,
        header=header,
        messages=(header + "\n" + body_chunks[0], *body_chunks[1:]),
        banner_filename=message_type.banner_filename,
    )


def load_banner_bytes(message_type: MessageType) -> bytes:
    filename = message_type.banner_filename
    path = BANNER_DIR / filename
    try:
        data = path.read_bytes()
    except FileNotFoundError:
        raise ConfigError(f"banner asset not found: {filename}") from None
    except IsADirectoryError:
        raise ConfigError(f"banner asset is not a regular file: {filename}") from None
    except PermissionError:
        raise ConfigError(f"banner asset not readable: {filename}") from None
    except OSError as exc:
        raise ConfigError(
            f"cannot read banner asset: {filename} ({type(exc).__name__})"
        ) from None
    if not data:
        raise ConfigError(f"banner asset is empty: {filename}")
    return data


def _post_request(url: str, payload: bytes, headers: dict[str, str]) -> bytes:
    try:
        request = urllib.request.Request(url, data=payload, headers=headers, method="POST")
        with urllib.request.urlopen(request, timeout=REQUEST_TIMEOUT_SECONDS) as response:
            return response.read()
    except urllib.error.HTTPError as exc:
        code = exc.code
        exc.close()
        raise DeliveryError(f"telegram http error: {code}") from None
    except (
        urllib.error.URLError,
        TimeoutError,
        OSError,
        http.client.HTTPException,
    ) as exc:
        raise DeliveryError(f"network error: {type(exc).__name__}") from None
    except ValueError as exc:
        raise DeliveryError(f"request error: {type(exc).__name__}") from None


def _verify_response(body: bytes) -> None:
    try:
        data = json.loads(body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError):
        raise DeliveryError("telegram response error: invalid JSON") from None
    if not isinstance(data, dict) or data.get("ok") is not True:
        raise DeliveryError("telegram response error: not ok")


def send_message_chunk(config: Config, text: str, disable_notification: bool) -> None:
    url = f"{config.api_base}/bot{config.token}/sendMessage"
    payload = json.dumps(
        {
            "chat_id": config.chat_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_notification": disable_notification,
            "disable_web_page_preview": True,
        },
        ensure_ascii=False,
    ).encode("utf-8")
    body = _post_request(url, payload, {"Content-Type": "application/json"})
    _verify_response(body)


def build_photo_multipart(
    *,
    chat_id: int,
    caption: str,
    disable_notification: bool,
    photo_filename: str,
    photo_bytes: bytes,
    boundary: str | None = None,
) -> tuple[str, bytes]:
    caption_bytes = caption.encode("utf-8")
    filename_bytes = photo_filename.encode("utf-8")
    if boundary is None:
        while True:
            candidate = f"----GhostLinkReport{secrets.token_hex(16)}"
            marker = candidate.encode("ascii")
            if (
                marker not in caption_bytes
                and marker not in filename_bytes
                and marker not in photo_bytes
            ):
                boundary = candidate
                break
    parts = [
        (
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="chat_id"\r\n'
            f"\r\n"
            f"{chat_id}\r\n"
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="caption"\r\n'
            f"\r\n"
        ).encode("utf-8"),
        caption_bytes,
        (
            f"\r\n--{boundary}\r\n"
            f'Content-Disposition: form-data; name="parse_mode"\r\n'
            f"\r\n"
            f"HTML\r\n"
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="disable_notification"\r\n'
            f"\r\n"
            f"{'true' if disable_notification else 'false'}\r\n"
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="photo"; filename="{photo_filename}"\r\n'
            f"Content-Type: image/webp\r\n"
            f"\r\n"
        ).encode("utf-8"),
        photo_bytes,
        f"\r\n--{boundary}--\r\n".encode("ascii"),
    ]
    return boundary, b"".join(parts)


def send_photo(
    config: Config,
    *,
    caption: str,
    filename: str,
    photo_bytes: bytes,
    disable_notification: bool,
) -> None:
    boundary, payload = build_photo_multipart(
        chat_id=config.chat_id,
        caption=caption,
        disable_notification=disable_notification,
        photo_filename=filename,
        photo_bytes=photo_bytes,
    )
    url = f"{config.api_base}/bot{config.token}/sendPhoto"
    body = _post_request(
        url,
        payload,
        {"Content-Type": f"multipart/form-data; boundary={boundary}"},
    )
    _verify_response(body)


def send_report(config: Config, plan: ReportPlan) -> int:
    sent = 0
    if plan.banner_filename is not None:
        if plan.banner_bytes is None:
            raise DeliveryError("telegram upload error: missing banner data")
        send_photo(
            config,
            caption=plan.messages[0],
            filename=plan.banner_filename,
            photo_bytes=plan.banner_bytes,
            disable_notification=plan.silent,
        )
        sent += 1
        remaining = plan.messages[1:]
    else:
        remaining = plan.messages
    for chunk in remaining:
        send_message_chunk(config, chunk, plan.silent)
        sent += 1
    return sent


def print_dry_run(plan: ReportPlan) -> None:
    lengths = ", ".join(str(utf16_length(message)) for message in plan.messages)
    banner = plan.banner_filename or "none"
    print(
        f"dry run: type={plan.message_type.subtype} card={plan.message_type.card} "
        f"banner={banner} priority={plan.priority} "
        f"silent={str(plan.silent).lower()} notify={str(not plan.silent).lower()} "
        f"messages={len(plan.messages)}"
    )
    print(f"dry run chunks (UTF-16 units): {lengths}")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/telegram-report.py",
        description=(
            "Send an orchestrator report with a category banner to the owner's Telegram chat "
            "through the Bot API. The body is Telegram HTML by default; the script generates "
            "the category/priority header and splits long reports into HTML-safe captions and "
            "sequential chunks. trace/status categories are silent by default."
        ),
        epilog=(
            "message types:\n"
            "  trace.<ack|note|step|progress|debug>      -> trace.step.webp (silent)\n"
            "  status.<plan|session|service|control>     -> status.session.webp (silent)\n"
            "  report.<answer|result|summary|artifact>   -> report.result.webp\n"
            "  report.milestone                          -> report.milestone.webp\n"
            "  question.<choice|input|clarify>           -> question.choice.webp\n"
            "  question.confirm                          -> question.confirm.webp\n"
            "  warning.<soft|retry>                      -> warning.soft.webp\n"
            "  warning.action                            -> warning.action.webp\n"
            "  error.<tool|run|system|blocked>           -> error.tool.webp\n"
            "  security.<permission|alert|blocked>       -> security.alert.webp\n"
            "  bare categories use defaults: trace.step, status.session, report.summary,\n"
            "  question.choice, warning.action, error.tool, security.alert (default report.summary)\n"
            "\n"
            "configuration (values are never printed):\n"
            f"  {TOKEN_FILE_ENV}  bot token file (default {DEFAULT_TOKEN_FILE})\n"
            f"  {CHAT_ID_ENV}       numeric chat ID override\n"
            f"  {CHAT_ID_FILE_ENV}  chat ID file (default {DEFAULT_CHAT_ID_FILE})\n"
            f"  {API_BASE_ENV}    Bot API base URL (default {DEFAULT_API_BASE})\n"
            "\n"
            "examples:\n"
            "  scripts/telegram-report.py --type report.result --priority P1 'Stage: tests green.'\n"
            "  printf '<b>Done</b>\\n' | scripts/telegram-report.py --type report.milestone\n"
            "  scripts/telegram-report.py --plain --type trace.step 'plain <text> & more'\n"
            "  scripts/telegram-report.py --dry-run --type security.alert < report.txt\n"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "message",
        nargs="*",
        metavar="MESSAGE",
        help="report body as Telegram HTML by default; if omitted, read from stdin",
    )
    parser.add_argument(
        "--type",
        default=DEFAULT_MESSAGE_TYPE,
        metavar="TYPE",
        help=f"message category or type.subtype (default {DEFAULT_MESSAGE_TYPE})",
    )
    parser.add_argument(
        "--priority",
        default=DEFAULT_PRIORITY,
        metavar="PRIORITY",
        help=f"report priority P0..P4 (default {DEFAULT_PRIORITY})",
    )
    parser.add_argument(
        "--plain",
        action="store_true",
        help="HTML-escape literal text input instead of treating it as Telegram HTML",
    )
    parser.add_argument(
        "--silent",
        action="store_true",
        help="force disable_notification=true (mutually exclusive with --loud)",
    )
    parser.add_argument(
        "--loud",
        action="store_true",
        help="force disable_notification=false (mutually exclusive with --silent)",
    )
    parser.add_argument(
        "--no-banner",
        action="store_true",
        help="send HTML messages only (no sendPhoto banner upload)",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help=(
            "validate configuration and print planned type, card/banner, priority, "
            "silent/notify state, message count, and chunk UTF-16 lengths without sending"
        ),
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        message = read_message(args.message)
        message_type = resolve_message_type(args.type)
        priority = normalize_priority(args.priority)
        if args.silent and args.loud:
            raise ConfigError("--silent and --loud are mutually exclusive")
        silent = (
            True
            if args.silent
            else False
            if args.loud
            else default_silent(message_type.category)
        )
        plan = build_report_plan(
            message,
            message_type=message_type,
            priority=priority,
            silent=silent,
            plain=args.plain,
            no_banner=args.no_banner,
        )
        if plan.banner_filename is not None:
            plan = replace(plan, banner_bytes=load_banner_bytes(message_type))
        config = load_config()
    except ConfigError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.dry_run:
        print_dry_run(plan)
        return 0

    try:
        sent = send_report(config, plan)
    except DeliveryError as exc:
        print(exc, file=sys.stderr)
        return 1
    print(f"sent {sent} message(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
