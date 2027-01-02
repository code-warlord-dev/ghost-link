#!/usr/bin/env python3
"""Read-only health check for hybrid and post-cutover GhostLink deployments.

The tool inspects systemd unit state and single-poller topology in either
hybrid mode (default) or cutover mode, the unauthenticated OpenCode loopback
health endpoint, and optionally the SQLite state database opened with a
read-only URI. It never starts or stops services, writes the database, runs
sudo, reads credentials, or prints tokens, user/chat/session/run identifiers,
rows, message content, response bodies, or raw exception text.

Exit codes: 0 when no check fails (warnings are allowed), 1 when any check
fails, 2 for usage or invalid arguments.
"""

from __future__ import annotations

import argparse
import http.client
import json
import os
import sqlite3
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass

DEFAULT_BASE_URL = "http://127.0.0.1:4096"
DEFAULT_EXPECTED_SCHEMA = 10
DEFAULT_TIMEOUT_SECONDS = 5.0
MAX_HEALTH_BODY_BYTES = 64 * 1024
LOOPBACK_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})

_ACTIVE_STATES = frozenset(
    {
        "active",
        "inactive",
        "failed",
        "activating",
        "deactivating",
        "reloading",
        "refreshing",
        "maintenance",
    }
)
_ENABLED_STATES = frozenset(
    {
        "enabled",
        "enabled-runtime",
        "linked",
        "linked-runtime",
        "masked",
        "masked-runtime",
        "static",
        "indirect",
        "disabled",
        "generated",
        "transient",
        "bad",
    }
)
_ATTACHMENT_TABLES = ("inbox", "pending_actions", "queued_prompts")
_V10_TABLES = ("chat_settings", "session_aliases", "bridge_cursors")


class UsageError(ValueError):
    """Invalid user input; the message is static and safe to print."""


@dataclass(frozen=True)
class CheckResult:
    name: str
    status: str
    detail: str


class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def query_systemd_state(
    unit: str,
    verb: str,
    *,
    user: bool = False,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> str | None:
    """Return a normalized systemd state token, or None when unavailable.

    Only allowlisted static tokens leave this helper; command output and
    stderr are never returned or printed. Tests may replace this function.
    """
    if verb not in {"is-active", "is-enabled"}:
        return None
    command = ["systemctl"]
    if user:
        command.append("--user")
    command.extend([verb, unit])
    try:
        completed = subprocess.run(
            command,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    lines = [
        line.strip()
        for line in (completed.stdout or "").splitlines()
        if line.strip()
    ]
    token = lines[0] if lines else ""
    allowed = _ACTIVE_STATES if verb == "is-active" else _ENABLED_STATES
    return token if token in allowed else None


def validate_base_url(raw: str) -> str:
    """Validate and normalize a loopback HTTP(S) base URL."""
    if not isinstance(raw, str):
        raise UsageError("--base-url must be an http(s) loopback URL")
    value = raw.strip()
    if not value or any(
        ord(char) < 32 or ord(char) == 127 or char.isspace() for char in value
    ):
        raise UsageError("--base-url must be an http(s) loopback URL")
    try:
        parsed = urllib.parse.urlsplit(value)
        parsed.port
    except ValueError:
        raise UsageError("--base-url must be an http(s) loopback URL") from None
    if parsed.scheme.lower() not in {"http", "https"}:
        raise UsageError("--base-url must use http or https")
    if parsed.username is not None or parsed.password is not None:
        raise UsageError("--base-url must not contain credentials")
    if parsed.query or parsed.fragment:
        raise UsageError("--base-url must not contain a query or fragment")
    host = (parsed.hostname or "").lower()
    if not host or host not in LOOPBACK_HOSTS:
        raise UsageError(
            "--base-url host must be loopback (127.0.0.1, localhost, or ::1)"
        )
    if not parsed.netloc:
        raise UsageError("--base-url must include a loopback host")
    return value.rstrip("/")


def check_opencode_health(base_url: str, timeout: float) -> CheckResult:
    """Probe unauthenticated loopback /api/info and require 401 JSON object."""
    name = "opencode_health"
    url = f"{base_url}/api/info"
    request = urllib.request.Request(
        url, method="GET", headers={"Accept": "application/json"}
    )
    opener = urllib.request.build_opener(
        urllib.request.ProxyHandler({}), _NoRedirectHandler()
    )
    try:
        with opener.open(request, timeout=timeout) as response:
            status = response.status
            return CheckResult(
                name,
                "FAIL",
                f"expected HTTP 401 JSON object; got HTTP {status}",
            )
    except urllib.error.HTTPError as error:
        status = error.code
        try:
            if status != 401:
                return CheckResult(
                    name,
                    "FAIL",
                    f"expected HTTP 401 JSON object; got HTTP {status}",
                )
            try:
                content_type = (
                    error.headers.get("Content-Type") or ""
                ).lower()
            except Exception:
                content_type = ""
            if "application/json" not in content_type:
                return CheckResult(
                    name,
                    "FAIL",
                    "expected HTTP 401 JSON object; non-JSON content type",
                )
            try:
                body = error.read(MAX_HEALTH_BODY_BYTES + 1)
            except Exception:
                return CheckResult(
                    name,
                    "FAIL",
                    "expected HTTP 401 JSON object; unreadable response body",
                )
            if len(body) > MAX_HEALTH_BODY_BYTES:
                return CheckResult(
                    name,
                    "FAIL",
                    "expected HTTP 401 JSON object; response body too large",
                )
            try:
                parsed = json.loads(body.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError):
                return CheckResult(
                    name,
                    "FAIL",
                    "expected HTTP 401 JSON object; malformed JSON body",
                )
            if not isinstance(parsed, dict):
                return CheckResult(
                    name,
                    "FAIL",
                    "expected HTTP 401 JSON object; body is not an object",
                )
            return CheckResult(
                name,
                "PASS",
                "loopback /api/info returned HTTP 401 JSON object",
            )
        finally:
            try:
                error.close()
            except Exception:
                pass
    except (
        urllib.error.URLError,
        TimeoutError,
        OSError,
        http.client.HTTPException,
        ValueError,
    ):
        return CheckResult(
            name, "FAIL", "opencode health request failed or timed out"
        )
    except Exception:
        return CheckResult(
            name, "FAIL", "opencode health request failed or timed out"
        )


def _open_sqlite_readonly(path: str, timeout: float) -> sqlite3.Connection:
    absolute = os.path.abspath(path)
    quoted = urllib.parse.quote(absolute, safe="/")
    uri = f"file:{quoted}?mode=ro"
    connection = sqlite3.connect(uri, uri=True, timeout=timeout)
    connection.execute("PRAGMA user_version").fetchone()
    return connection


def check_database(
    db_path: str,
    expected_schema: int,
    skip_systemd: bool,
    daemon_active: bool | None,
    timeout: float,
) -> list[CheckResult]:
    """Run read-only SQLite checks with aggregate/static output only."""
    checks: list[CheckResult] = []
    try:
        connection = _open_sqlite_readonly(db_path, timeout)
    except (sqlite3.Error, OSError):
        return [
            CheckResult(
                "db_readonly",
                "FAIL",
                "database missing, unreadable, or corrupt",
            )
        ]
    checks.append(CheckResult("db_readonly", "PASS", "database opened read-only"))
    try:
        try:
            row = connection.execute("PRAGMA user_version").fetchone()
            version = int(row[0]) if row and row[0] is not None else None
            if version == expected_schema:
                checks.append(
                    CheckResult(
                        "db_schema",
                        "PASS",
                        f"schema version {version} matches expected",
                    )
                )
            else:
                checks.append(
                    CheckResult(
                        "db_schema",
                        "FAIL",
                        "schema version mismatch "
                        f"(expected {expected_schema}, found {version})",
                    )
                )
        except (sqlite3.Error, OSError, ValueError, TypeError):
            checks.append(
                CheckResult(
                    "db_schema",
                    "FAIL",
                    "schema version unreadable or database corrupt",
                )
            )

        if expected_schema >= 10:
            try:
                existing_tables = {
                    row[0]
                    for row in connection.execute(
                        "SELECT name FROM sqlite_master WHERE type = 'table'"
                    ).fetchall()
                }
                if all(table in existing_tables for table in _V10_TABLES):
                    checks.append(
                        CheckResult(
                            "db_v10_tables",
                            "PASS",
                            "required v10 tables present",
                        )
                    )
                else:
                    checks.append(
                        CheckResult(
                            "db_v10_tables",
                            "FAIL",
                            "required v10 tables missing",
                        )
                    )
            except (sqlite3.Error, OSError, TypeError):
                checks.append(
                    CheckResult(
                        "db_v10_tables",
                        "FAIL",
                        "required v10 tables unavailable",
                    )
                )
        else:
            checks.append(
                CheckResult(
                    "db_v10_tables",
                    "SKIP",
                    "v10 tables not required for expected schema < 10",
                )
            )

        try:
            rows = connection.execute("PRAGMA quick_check").fetchmany(2)
            if (
                len(rows) == 1
                and len(rows[0]) >= 1
                and rows[0][0] == "ok"
            ):
                checks.append(
                    CheckResult("db_quick_check", "PASS", "quick_check ok")
                )
            else:
                checks.append(
                    CheckResult("db_quick_check", "FAIL", "quick_check failed")
                )
        except (sqlite3.Error, OSError):
            checks.append(
                CheckResult(
                    "db_quick_check",
                    "FAIL",
                    "quick_check failed or database corrupt",
                )
            )

        marker: int | None = None
        marker_query_ok = True
        try:
            row = connection.execute(
                "SELECT value FROM runtime_state WHERE key = 'clean_shutdown'"
            ).fetchone()
            marker = int(row[0]) if row is not None else None
        except (sqlite3.Error, OSError, ValueError, TypeError):
            marker_query_ok = False

        if not marker_query_ok:
            checks.append(
                CheckResult(
                    "db_clean_shutdown",
                    "FAIL",
                    "runtime_state clean_shutdown unavailable",
                )
            )
        elif marker not in (0, 1):
            checks.append(
                CheckResult(
                    "db_clean_shutdown",
                    "FAIL",
                    "runtime_state clean_shutdown missing or invalid",
                )
            )
        elif skip_systemd:
            checks.append(
                CheckResult(
                    "db_clean_shutdown",
                    "PASS",
                    "clean_shutdown marker present (systemd checks skipped)",
                )
            )
        elif daemon_active is None:
            checks.append(
                CheckResult(
                    "db_clean_shutdown",
                    "SKIP",
                    "daemon state unavailable for clean_shutdown comparison",
                )
            )
        else:
            expected = 0 if daemon_active else 1
            if marker == expected:
                checks.append(
                    CheckResult(
                        "db_clean_shutdown",
                        "PASS",
                        "clean_shutdown consistent with ghost-linkd.service state",
                    )
                )
            else:
                checks.append(
                    CheckResult(
                        "db_clean_shutdown",
                        "FAIL",
                        "clean_shutdown mismatch with ghost-linkd.service state",
                    )
                )

        try:
            count = int(
                connection.execute(
                    "SELECT COUNT(*) FROM runs "
                    "WHERE status IN ('running','awaiting_input')"
                ).fetchone()[0]
            )
            if count == 0:
                checks.append(
                    CheckResult("db_active_runs", "PASS", "active runs: 0")
                )
            else:
                checks.append(
                    CheckResult(
                        "db_active_runs", "WARN", f"active runs: {count}"
                    )
                )
        except (sqlite3.Error, OSError, ValueError, TypeError):
            checks.append(
                CheckResult(
                    "db_active_runs", "FAIL", "runs aggregate unavailable"
                )
            )

        try:
            count = int(
                connection.execute(
                    "SELECT COUNT(*) FROM outbox "
                    "WHERE status IN ('pending','sending')"
                ).fetchone()[0]
            )
            if count == 0:
                checks.append(
                    CheckResult(
                        "db_outbox", "PASS", "outbox pending/sending: 0"
                    )
                )
            else:
                checks.append(
                    CheckResult(
                        "db_outbox",
                        "WARN",
                        f"outbox pending/sending: {count}",
                    )
                )
        except (sqlite3.Error, OSError, ValueError, TypeError):
            checks.append(
                CheckResult(
                    "db_outbox", "FAIL", "outbox aggregate unavailable"
                )
            )

        total_rows = 0
        suspicious_rows = 0
        attachment_error = False
        for table in _ATTACHMENT_TABLES:
            try:
                total = int(
                    connection.execute(
                        f"SELECT COUNT(*) FROM {table} "
                        "WHERE attachment_json IS NOT NULL"
                    ).fetchone()[0]
                )
                suspicious = int(
                    connection.execute(
                        f"SELECT COUNT(*) FROM {table} "
                        "WHERE attachment_json IS NOT NULL AND ("
                        "LOWER(attachment_json) LIKE '%base64%' OR "
                        "LOWER(attachment_json) LIKE '%data:image%' OR "
                        "LOWER(attachment_json) LIKE '%data:%')"
                    ).fetchone()[0]
                )
            except (sqlite3.Error, OSError, ValueError, TypeError):
                attachment_error = True
                break
            total_rows += total
            suspicious_rows += suspicious

        if attachment_error:
            checks.append(
                CheckResult(
                    "db_attachment_metadata",
                    "FAIL",
                    "attachment metadata columns unavailable or unreadable",
                )
            )
        else:
            status = "FAIL" if suspicious_rows > 0 else "PASS"
            checks.append(
                CheckResult(
                    "db_attachment_metadata",
                    status,
                    f"attachment metadata rows: {total_rows}; "
                    f"base64/data URL patterns: {suspicious_rows}",
                )
            )
    finally:
        try:
            connection.close()
        except sqlite3.Error:
            pass
    return checks


def _append_cutover_systemd_checks(
    args: argparse.Namespace, checks: list[CheckResult]
) -> bool | None:
    opencode_active = query_systemd_state(
        "opencode.service", "is-active", timeout=args.timeout
    )
    opencode_enabled = query_systemd_state(
        "opencode.service", "is-enabled", timeout=args.timeout
    )
    if opencode_active == "active" and opencode_enabled == "enabled":
        checks.append(
            CheckResult(
                "opencode_service",
                "PASS",
                "opencode.service active and enabled",
            )
        )
    else:
        checks.append(
            CheckResult(
                "opencode_service",
                "FAIL",
                "expected opencode.service active and enabled",
            )
        )

    daemon_state = query_systemd_state(
        "ghost-linkd.service", "is-active", timeout=args.timeout
    )
    daemon_enabled = query_systemd_state(
        "ghost-linkd.service", "is-enabled", timeout=args.timeout
    )
    daemon_active = (
        daemon_state == "active" if daemon_state is not None else None
    )
    if daemon_state == "active" and daemon_enabled == "enabled":
        checks.append(
            CheckResult(
                "ghost_linkd_service",
                "PASS",
                "ghost-linkd.service active and enabled",
            )
        )
    else:
        checks.append(
            CheckResult(
                "ghost_linkd_service",
                "FAIL",
                "expected ghost-linkd.service active and enabled",
            )
        )

    if bool(args.skip_bridge):
        checks.append(
            CheckResult("bridge_service", "SKIP", "bridge check skipped")
        )
        checks.append(
            CheckResult("single_poller", "SKIP", "bridge check skipped")
        )
        return daemon_active

    bridge_active = query_systemd_state(
        "ghostlink-telegram-bridge.service",
        "is-active",
        user=True,
        timeout=args.timeout,
    )
    bridge_enabled = query_systemd_state(
        "ghostlink-telegram-bridge.service",
        "is-enabled",
        user=True,
        timeout=args.timeout,
    )
    if bridge_active is None or bridge_enabled is None:
        checks.append(
            CheckResult(
                "bridge_service",
                "SKIP",
                "user systemd bus unavailable for bridge state",
            )
        )
        checks.append(
            CheckResult(
                "single_poller",
                "SKIP",
                "bridge state unavailable",
            )
        )
        return daemon_active

    if bridge_active == "inactive" and bridge_enabled == "disabled":
        checks.append(
            CheckResult(
                "bridge_service",
                "PASS",
                "ghostlink-telegram-bridge.service inactive and disabled",
            )
        )
    else:
        observed = []
        if bridge_active == "active":
            observed.append("active")
        if bridge_enabled == "enabled":
            observed.append("enabled")
        if observed:
            detail = (
                "expected ghostlink-telegram-bridge.service inactive and "
                "disabled; observed " + " and ".join(observed)
            )
        else:
            detail = (
                "expected ghostlink-telegram-bridge.service inactive and "
                "disabled"
            )
        checks.append(CheckResult("bridge_service", "FAIL", detail))

    if daemon_active is None:
        checks.append(
            CheckResult(
                "single_poller",
                "SKIP",
                "ghost-linkd.service state unavailable",
            )
        )
    elif daemon_active and bridge_active == "inactive":
        checks.append(
            CheckResult(
                "single_poller",
                "PASS",
                "ghost-linkd.service active; bridge inactive (sole poller)",
            )
        )
    elif daemon_active and bridge_active == "active":
        checks.append(
            CheckResult(
                "single_poller",
                "FAIL",
                "both ghost-linkd.service and bridge active "
                "(token polling conflict)",
            )
        )
    elif daemon_active:
        checks.append(
            CheckResult(
                "single_poller",
                "WARN",
                "ghost-linkd.service active; bridge not inactive",
            )
        )
    elif bridge_active == "active":
        checks.append(
            CheckResult(
                "single_poller",
                "WARN",
                "fallback bridge active; ghost-linkd.service not active "
                "(daemon not sole poller)",
            )
        )
    else:
        checks.append(
            CheckResult(
                "single_poller",
                "WARN",
                "no bot poller active (bot silent)",
            )
        )
    return daemon_active


def run_checks(args: argparse.Namespace) -> list[CheckResult]:
    checks: list[CheckResult] = []
    skip_systemd = bool(args.skip_systemd)
    skip_bridge = bool(args.skip_bridge)
    mode = getattr(args, "mode", "hybrid")
    daemon_active: bool | None = None

    if skip_systemd:
        if mode == "cutover":
            checks.extend(
                [
                    CheckResult(
                        "opencode_service", "SKIP", "systemd checks skipped"
                    ),
                    CheckResult(
                        "ghost_linkd_service", "SKIP", "systemd checks skipped"
                    ),
                    CheckResult(
                        "bridge_service", "SKIP", "systemd checks skipped"
                    ),
                    CheckResult(
                        "single_poller", "SKIP", "systemd checks skipped"
                    ),
                ]
            )
        else:
            checks.extend(
                [
                    CheckResult(
                        "opencode_service", "SKIP", "systemd checks skipped"
                    ),
                    CheckResult(
                        "ghost_linkd_enabled", "SKIP", "systemd checks skipped"
                    ),
                    CheckResult(
                        "bridge_service", "SKIP", "systemd checks skipped"
                    ),
                    CheckResult(
                        "hybrid_pollers", "SKIP", "systemd checks skipped"
                    ),
                ]
            )
    elif mode == "cutover":
        daemon_active = _append_cutover_systemd_checks(args, checks)
    else:
        opencode_active = query_systemd_state(
            "opencode.service", "is-active", timeout=args.timeout
        )
        opencode_enabled = query_systemd_state(
            "opencode.service", "is-enabled", timeout=args.timeout
        )
        if opencode_active == "active" and opencode_enabled == "enabled":
            checks.append(
                CheckResult(
                    "opencode_service",
                    "PASS",
                    "opencode.service active and enabled",
                )
            )
        else:
            checks.append(
                CheckResult(
                    "opencode_service",
                    "FAIL",
                    "expected opencode.service active and enabled",
                )
            )

        daemon_state = query_systemd_state(
            "ghost-linkd.service", "is-active", timeout=args.timeout
        )
        daemon_enabled = query_systemd_state(
            "ghost-linkd.service", "is-enabled", timeout=args.timeout
        )
        daemon_active = (
            daemon_state == "active" if daemon_state is not None else None
        )
        if daemon_enabled == "disabled":
            checks.append(
                CheckResult(
                    "ghost_linkd_enabled",
                    "PASS",
                    "ghost-linkd.service disabled",
                )
            )
        else:
            checks.append(
                CheckResult(
                    "ghost_linkd_enabled",
                    "FAIL",
                    "expected ghost-linkd.service disabled",
                )
            )

        if skip_bridge:
            checks.append(
                CheckResult(
                    "bridge_service", "SKIP", "bridge check skipped"
                )
            )
            checks.append(
                CheckResult(
                    "hybrid_pollers", "SKIP", "bridge check skipped"
                )
            )
        else:
            bridge_state = query_systemd_state(
                "ghostlink-telegram-bridge.service",
                "is-active",
                user=True,
                timeout=args.timeout,
            )
            if bridge_state is None:
                checks.append(
                    CheckResult(
                        "bridge_service",
                        "SKIP",
                        "user systemd bus unavailable for bridge state",
                    )
                )
                checks.append(
                    CheckResult(
                        "hybrid_pollers",
                        "SKIP",
                        "bridge state unavailable",
                    )
                )
            else:
                if bridge_state == "active":
                    checks.append(
                        CheckResult(
                            "bridge_service",
                            "PASS",
                            "ghostlink-telegram-bridge.service active",
                        )
                    )
                else:
                    checks.append(
                        CheckResult(
                            "bridge_service",
                            "WARN",
                            "ghostlink-telegram-bridge.service not active",
                        )
                    )

                if daemon_active is None:
                    checks.append(
                        CheckResult(
                            "hybrid_pollers",
                            "SKIP",
                            "ghost-linkd.service state unavailable",
                        )
                    )
                elif daemon_active and bridge_state == "active":
                    checks.append(
                        CheckResult(
                            "hybrid_pollers",
                            "FAIL",
                            "both ghost-linkd.service and bridge active "
                            "(token polling conflict)",
                        )
                    )
                elif not daemon_active and bridge_state == "active":
                    checks.append(
                        CheckResult(
                            "hybrid_pollers",
                            "PASS",
                            "local bridge active; ghost-linkd.service inactive",
                        )
                    )
                elif daemon_active and bridge_state != "active":
                    checks.append(
                        CheckResult(
                            "hybrid_pollers",
                            "WARN",
                            "manual ghost-linkd.service window; bridge inactive",
                        )
                    )
                else:
                    checks.append(
                        CheckResult(
                            "hybrid_pollers",
                            "WARN",
                            "no bot poller active (bot silent)",
                        )
                    )

    checks.append(check_opencode_health(args.base_url, args.timeout))

    if getattr(args, "db", None):
        checks.extend(
            check_database(
                args.db,
                args.expected_schema,
                skip_systemd,
                daemon_active,
                args.timeout,
            )
        )
    return checks


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/health-check.py",
        description=(
            "Read-only health check for hybrid and post-cutover GhostLink "
            "deployments. --mode hybrid (default) verifies opencode "
            "active+enabled, ghost-linkd disabled/manual, the local user "
            "bridge, and hybrid single-poller rules. --mode cutover verifies "
            "opencode and ghost-linkd active+enabled, the local user bridge "
            "inactive+disabled, and ghost-linkd as sole poller. Also checks "
            "unauthenticated OpenCode loopback /api/info (expects HTTP 401 "
            "JSON object) and optional SQLite checks via a read-only URI. "
            "Never mutates host state, runs sudo, or prints secrets, IDs, "
            "rows, paths, response bodies, or raw exception text."
        ),
        epilog=(
            "checks:\n"
            "  opencode_service       opencode.service active+enabled (both modes)\n"
            "  --mode hybrid (default):\n"
            "    ghost_linkd_enabled  ghost-linkd.service disabled\n"
            "    bridge_service       user ghostlink-telegram-bridge.service active\n"
            "    hybrid_pollers       single poller; manual window/no poller warn, "
            "both active fail\n"
            "  --mode cutover:\n"
            "    ghost_linkd_service  ghost-linkd.service active+enabled\n"
            "    bridge_service       user ghostlink-telegram-bridge.service "
            "inactive+disabled\n"
            "    single_poller        ghost-linkd sole poller; both active fail, "
            "fallback/no poller warn\n"
            "  opencode_health        GET {base_url}/api/info -> HTTP 401 JSON object\n"
            "  db_readonly            optional --db opened with mode=ro\n"
            "  db_schema              PRAGMA user_version == --expected-schema\n"
            "  db_v10_tables          v10 tables present (expected schema >= 10; skip for 9)\n"
            "  db_quick_check         PRAGMA quick_check == ok\n"
            "  db_clean_shutdown      runtime_state.clean_shutdown consistent with daemon\n"
            "  db_active_runs         active run count aggregate (warn when >0)\n"
            "  db_outbox              pending/sending outbox count (warn when >0)\n"
            "  db_attachment_metadata metadata row count; fail on base64/data URL patterns\n"
            "\n"
            "exit codes:\n"
            "  0  no failures (warnings allowed)\n"
            "  1  one or more failed checks\n"
            "  2  usage or invalid arguments (including non-loopback --base-url)\n"
            "\n"
            "examples:\n"
            "  scripts/health-check.py\n"
            "  scripts/health-check.py --mode hybrid --json\n"
            "  scripts/health-check.py --skip-bridge --db "
            "/var/lib/ghostlink/ghost-link.db\n"
            "  scripts/health-check.py --mode cutover --skip-db\n"
            "  sudo python3 scripts/health-check.py --mode cutover --skip-bridge "
            "--db /var/lib/ghostlink/ghost-link.db\n"
            "  scripts/health-check.py --skip-bridge --db "
            "/var/lib/ghostlink/ghost-link.db --expected-schema 9\n"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "--mode",
        choices=("hybrid", "cutover"),
        default="hybrid",
        help=(
            "deployment mode to validate: hybrid (default; ghost-linkd "
            "disabled/manual and user bridge active) or cutover "
            "(ghost-linkd active+enabled sole poller, user bridge "
            "inactive+disabled)"
        ),
    )
    parser.add_argument(
        "--base-url",
        default=DEFAULT_BASE_URL,
        metavar="URL",
        help=(
            "HTTP(S) loopback OpenCode base URL "
            f"(default {DEFAULT_BASE_URL})"
        ),
    )
    parser.add_argument(
        "--db",
        metavar="PATH",
        default=None,
        help="optional SQLite database path opened read-only (mode=ro)",
    )
    parser.add_argument(
        "--expected-schema",
        type=int,
        default=DEFAULT_EXPECTED_SCHEMA,
        metavar="N",
        help=(
            "expected PRAGMA user_version for --db "
            f"(default {DEFAULT_EXPECTED_SCHEMA}; use 9 for rollback/transition)"
        ),
    )
    parser.add_argument(
        "--skip-systemd",
        action="store_true",
        help="skip all systemd service and topology checks",
    )
    parser.add_argument(
        "--skip-bridge",
        action="store_true",
        help="skip the user bridge check and poller cross-check",
    )
    parser.add_argument(
        "--skip-db",
        action="store_true",
        help="skip optional database checks (default when --db is omitted)",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help=(
            "print stable JSON {ok, failures, warnings, checks:[{name,status,"
            "detail}]} instead of human-readable lines"
        ),
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=DEFAULT_TIMEOUT_SECONDS,
        metavar="SECONDS",
        help=(
            "timeout for systemd, HTTP, and SQLite waits "
            f"(default {DEFAULT_TIMEOUT_SECONDS:g})"
        ),
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.timeout <= 0:
        print("error: --timeout must be greater than 0", file=sys.stderr)
        return 2
    if args.expected_schema < 0:
        print(
            "error: --expected-schema must be non-negative", file=sys.stderr
        )
        return 2
    if args.db is not None and args.skip_db:
        print(
            "error: --db and --skip-db are mutually exclusive", file=sys.stderr
        )
        return 2
    try:
        args.base_url = validate_base_url(args.base_url)
    except UsageError as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    if args.skip_db:
        args.db = None

    checks = run_checks(args)
    failures = sum(1 for check in checks if check.status == "FAIL")
    warnings = sum(1 for check in checks if check.status == "WARN")

    if args.json:
        payload = {
            "ok": failures == 0,
            "failures": failures,
            "warnings": warnings,
            "checks": [
                {
                    "name": check.name,
                    "status": check.status,
                    "detail": check.detail,
                }
                for check in checks
            ],
        }
        print(json.dumps(payload, ensure_ascii=False))
    else:
        for check in checks:
            print(f"[{check.status}] {check.name}: {check.detail}")
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
