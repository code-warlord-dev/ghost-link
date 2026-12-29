#!/usr/bin/env python3
"""Send a plain-text orchestrator report to Telegram through the Bot API.

Configuration comes from local agent-only secret files or environment overrides:
  GHOSTLINK_TELEGRAM_TOKEN_FILE  path to the bot token file
  GHOSTLINK_REPORT_CHAT_ID       numeric chat ID (overrides the chat ID file)
  GHOSTLINK_REPORT_CHAT_ID_FILE  path to the chat ID file
  GHOSTLINK_TELEGRAM_API_BASE    Bot API base URL

The script never prints or logs the token, chat ID value, request URL, or response body.
"""

import argparse
import http.client
import json
import os
import re
import sys
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import urlsplit

MAX_MESSAGE_CHARS = 4000
REQUEST_TIMEOUT_SECONDS = 20
DEFAULT_API_BASE = "https://api.telegram.org"
DEFAULT_TOKEN_FILE = "~/.secrets/ghostlink_telegram_bot_token"
DEFAULT_CHAT_ID_FILE = "~/.secrets/ghostlink_owner_id"
TOKEN_FILE_ENV = "GHOSTLINK_TELEGRAM_TOKEN_FILE"
CHAT_ID_ENV = "GHOSTLINK_REPORT_CHAT_ID"
CHAT_ID_FILE_ENV = "GHOSTLINK_REPORT_CHAT_ID_FILE"
API_BASE_ENV = "GHOSTLINK_TELEGRAM_API_BASE"
INTEGER_PATTERN = re.compile(r"[+-]?[0-9]+")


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


def split_message(message: str, limit: int = MAX_MESSAGE_CHARS) -> list[str]:
    """Split text into chunks of at most ``limit`` characters on line boundaries."""
    if limit <= 0:
        raise ValueError("limit must be positive")
    chunks: list[str] = []
    start = 0
    length = len(message)
    while start < length:
        end = min(start + limit, length)
        if end < length:
            window = message[start:end]
            paragraph = window.rfind("\n\n")
            if paragraph > 0:
                end = start + paragraph + 2
            else:
                line = window.rfind("\n")
                if line > 0:
                    end = start + line + 1
        chunk = message[start:end].rstrip()
        if chunk:
            chunks.append(chunk)
        start = end
    return chunks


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


def send_chunk(config: Config, text: str) -> None:
    url = f"{config.api_base}/bot{config.token}/sendMessage"
    payload = json.dumps(
        {
            "chat_id": config.chat_id,
            "text": text,
            "disable_web_page_preview": True,
        },
        ensure_ascii=False,
    ).encode("utf-8")
    request = urllib.request.Request(
        url,
        data=payload,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=REQUEST_TIMEOUT_SECONDS) as response:
            body = response.read()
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

    try:
        data = json.loads(body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError):
        raise DeliveryError("telegram response error: invalid JSON") from None
    if not isinstance(data, dict) or data.get("ok") is not True:
        raise DeliveryError("telegram response error: not ok")


def send_chunks(config: Config, chunks: list[str]) -> int:
    sent = 0
    for chunk in chunks:
        send_chunk(config, chunk)
        sent += 1
    return sent


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/telegram-report.py",
        description=(
            "Send a plain-text orchestrator report to the owner's Telegram chat through "
            "the Bot API. Messages over 4000 characters are split into sequential chunks."
        ),
        epilog=(
            "configuration (values are never printed):\n"
            f"  {TOKEN_FILE_ENV}  bot token file (default {DEFAULT_TOKEN_FILE})\n"
            f"  {CHAT_ID_ENV}       numeric chat ID override\n"
            f"  {CHAT_ID_FILE_ENV}  chat ID file (default {DEFAULT_CHAT_ID_FILE})\n"
            f"  {API_BASE_ENV}    Bot API base URL (default {DEFAULT_API_BASE})\n"
            "\n"
            "examples:\n"
            "  scripts/telegram-report.py 'Stage: tests green. Next: review.'\n"
            "  printf 'Report text\\n' | scripts/telegram-report.py\n"
            "  scripts/telegram-report.py --dry-run < report.txt\n"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "message",
        nargs="*",
        metavar="MESSAGE",
        help="report text; if omitted, read from stdin",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="validate configuration and print planned chunk count and lengths without sending",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        message = read_message(args.message)
        config = load_config()
    except ConfigError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    chunks = split_message(message)
    if args.dry_run:
        lengths = ", ".join(str(len(chunk)) for chunk in chunks)
        print(f"dry run: {len(chunks)} message(s), char lengths: {lengths}")
        return 0

    try:
        sent = send_chunks(config, chunks)
    except DeliveryError as exc:
        print(exc, file=sys.stderr)
        return 1
    print(f"sent {sent} message(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
