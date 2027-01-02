"""Stdlib tests for scripts/health-check.py with loopback HTTP and temp SQLite."""

from __future__ import annotations

import contextlib
import http.server
import importlib.util
import io
import json
import os
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
SCRIPT_PATH = ROOT / "scripts" / "health-check.py"
FAKE_SECRET = "SECRET_MARKER_NOT_A_REAL_CREDENTIAL"

spec = importlib.util.spec_from_file_location(
    "health_check_under_test", SCRIPT_PATH
)
health_check = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = health_check
spec.loader.exec_module(health_check)


class RecordedRequest:
    def __init__(self, method, path, headers):
        self.method = method
        self.path = path
        self.headers = headers


class MockHealthServer:
    def __init__(
        self,
        *,
        status=401,
        body=b'{"auth": true}',
        content_type="application/json",
    ):
        self.requests = []
        self.status = status
        self.body = body
        self.content_type = content_type
        handler = self._make_handler()
        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(
            target=self.httpd.serve_forever,
            kwargs={"poll_interval": 0.05},
            daemon=True,
        )

    @property
    def base_url(self):
        return f"http://127.0.0.1:{self.port}"

    def start(self):
        self.thread.start()
        return self

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()
        self.thread.join(timeout=5)

    def _make_handler(self):
        server = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                server.requests.append(
                    RecordedRequest(
                        method=self.command,
                        path=self.path,
                        headers={key: value for key, value in self.headers.items()},
                    )
                )
                self.send_response(server.status)
                if server.content_type is not None:
                    self.send_header("Content-Type", server.content_type)
                self.send_header("Content-Length", str(len(server.body)))
                self.end_headers()
                self.wfile.write(server.body)

            def log_message(self, format, *args):
                pass

        return Handler


def unused_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class HealthCheckTestBase(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.addCleanup(self.tempdir.cleanup)

    def start_server(self, **kwargs):
        server = MockHealthServer(**kwargs).start()
        self.addCleanup(server.stop)
        return server

    def run_main(self, args):
        stdout = io.StringIO()
        stderr = io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(
            stderr
        ):
            try:
                code = health_check.main(args)
            except SystemExit as exc:
                code = exc.code if isinstance(exc.code, int) else 1
        return code, stdout.getvalue(), stderr.getvalue()

    def patch_systemd(
        self,
        *,
        opencode_active="active",
        opencode_enabled="enabled",
        daemon_active="inactive",
        daemon_enabled="disabled",
        bridge_active="active",
    ):
        states = {
            ("opencode.service", "is-active", False): opencode_active,
            ("opencode.service", "is-enabled", False): opencode_enabled,
            ("ghost-linkd.service", "is-active", False): daemon_active,
            ("ghost-linkd.service", "is-enabled", False): daemon_enabled,
            (
                "ghostlink-telegram-bridge.service",
                "is-active",
                True,
            ): bridge_active,
        }
        calls = []

        def fake(unit, verb, *, user=False, timeout=None):
            calls.append((unit, verb, user))
            return states.get((unit, verb, user))

        patcher = mock.patch.object(
            health_check, "query_systemd_state", side_effect=fake
        )
        patcher.start()
        self.addCleanup(patcher.stop)
        return calls

    def create_db(
        self,
        path,
        *,
        schema=10,
        clean_shutdown=1,
        active_runs=0,
        outbox_pending=0,
        metadata=None,
        with_attachment_columns=True,
        with_runtime_state=True,
        with_v10_tables=None,
    ):
        if with_v10_tables is None:
            with_v10_tables = int(schema) >= 10
        connection = sqlite3.connect(path)
        try:
            if with_v10_tables:
                connection.execute(
                    "CREATE TABLE chat_settings ("
                    "chat_id INTEGER PRIMARY KEY, "
                    "mode TEXT NOT NULL DEFAULT 'pult' "
                    "CHECK(mode IN ('pult','bridge')), "
                    "updated_at INTEGER NOT NULL)"
                )
                connection.execute(
                    "CREATE TABLE session_aliases ("
                    "id INTEGER PRIMARY KEY, "
                    "chat_id INTEGER NOT NULL, "
                    "project_name TEXT NOT NULL, "
                    "session_id TEXT NOT NULL, "
                    "alias TEXT NOT NULL, "
                    "created_at INTEGER NOT NULL, "
                    "UNIQUE(chat_id, alias), UNIQUE(chat_id, session_id))"
                )
                connection.execute(
                    "CREATE TABLE bridge_cursors ("
                    "chat_id INTEGER NOT NULL, "
                    "session_id TEXT NOT NULL, "
                    "last_message_id TEXT, "
                    "last_created INTEGER, "
                    "updated_at INTEGER NOT NULL, "
                    "PRIMARY KEY(chat_id, session_id))"
                )
            connection.execute(
                "CREATE TABLE runs (id INTEGER PRIMARY KEY AUTOINCREMENT, "
                "status TEXT NOT NULL)"
            )
            connection.execute(
                "CREATE TABLE outbox (id INTEGER PRIMARY KEY AUTOINCREMENT, "
                "status TEXT NOT NULL)"
            )
            if with_runtime_state:
                connection.execute(
                    "CREATE TABLE runtime_state (key TEXT PRIMARY KEY, "
                    "value INTEGER NOT NULL, updated_at INTEGER NOT NULL)"
                )
            for table_name in ("inbox", "pending_actions", "queued_prompts"):
                if with_attachment_columns:
                    connection.execute(
                        f"CREATE TABLE {table_name} ("
                        "id INTEGER PRIMARY KEY AUTOINCREMENT, "
                        "attachment_json TEXT NULL)"
                    )
                else:
                    connection.execute(
                        f"CREATE TABLE {table_name} ("
                        "id INTEGER PRIMARY KEY AUTOINCREMENT, "
                        "payload TEXT NULL)"
                    )
            for index in range(active_runs):
                status = "running" if index % 2 == 0 else "awaiting_input"
                connection.execute(
                    "INSERT INTO runs(status) VALUES (?)", (status,)
                )
            connection.execute("INSERT INTO runs(status) VALUES ('done')")
            for index in range(outbox_pending):
                status = "pending" if index % 2 == 0 else "sending"
                connection.execute(
                    "INSERT INTO outbox(status) VALUES (?)", (status,)
                )
            connection.execute("INSERT INTO outbox(status) VALUES ('done')")
            if with_runtime_state and clean_shutdown is not None:
                connection.execute(
                    "INSERT INTO runtime_state(key, value, updated_at) "
                    "VALUES ('clean_shutdown', ?, 0)",
                    (clean_shutdown,),
                )
            if metadata:
                for table_name, values in metadata.items():
                    for value in values:
                        connection.execute(
                            f"INSERT INTO {table_name}(attachment_json) "
                            "VALUES (?)",
                            (value,),
                        )
            connection.execute(f"PRAGMA user_version = {int(schema)}")
            connection.commit()
        finally:
            connection.close()
        return Path(path)

    def assert_no_unexpected_leak(self, text, *forbidden):
        for value in forbidden:
            with self.subTest(forbidden=value):
                self.assertNotIn(value, text)

    def statuses(self, stdout):
        result = {}
        for line in stdout.strip().splitlines():
            if not line.startswith("["):
                continue
            tag, rest = line[1:].split("] ", 1)
            name, detail = rest.split(": ", 1)
            result[name] = (tag, detail)
        return result


class HealthHttpTests(HealthCheckTestBase):
    def test_401_with_json_object_passes_without_auth(self):
        server = self.start_server(
            status=401,
            content_type="application/json; charset=utf-8",
            body=b'{"authenticated": false, "value": 1}',
        )
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--skip-db",
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        self.assertIn(
            "[PASS] opencode_health: loopback /api/info returned HTTP 401 JSON object",
            stdout,
        )
        self.assertEqual(len(server.requests), 1)
        request = server.requests[0]
        self.assertEqual(request.method, "GET")
        self.assertEqual(request.path, "/api/info")
        self.assertNotIn("Authorization", request.headers)

    def test_200_html_fails_without_echoing_body(self):
        server = self.start_server(
            status=200,
            content_type="text/html",
            body=f"<html>{FAKE_SECRET}</html>".encode(),
        )
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--skip-db",
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn("[FAIL] opencode_health:", stdout)
        self.assertIn("got HTTP 200", stdout)
        self.assert_no_unexpected_leak(stdout + stderr, FAKE_SECRET, "text/html")

    def test_200_json_fails_even_with_json_content(self):
        server = self.start_server(
            status=200,
            content_type="application/json",
            body=json.dumps({"secret": FAKE_SECRET}).encode(),
        )
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--skip-db",
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn("[FAIL] opencode_health:", stdout)
        self.assert_no_unexpected_leak(stdout + stderr, FAKE_SECRET)

    def test_401_non_json_content_type_fails(self):
        server = self.start_server(
            status=401,
            content_type="text/html",
            body=b'{"authenticated": false}',
        )
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--skip-db",
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn("non-JSON content type", stdout)
        self.assert_no_unexpected_leak(stdout + stderr, FAKE_SECRET)

    def test_401_malformed_or_non_object_json_fails(self):
        cases = [
            ("malformed JSON body", b"{not-json " + FAKE_SECRET.encode()),
            ("body is not an object", json.dumps([FAKE_SECRET]).encode()),
        ]
        for expected_reason, body in cases:
            with self.subTest(expected_reason=expected_reason):
                server = self.start_server(
                    status=401,
                    content_type="application/json",
                    body=body,
                )
                code, stdout, stderr = self.run_main(
                    [
                        "--skip-systemd",
                        "--skip-db",
                        "--base-url",
                        server.base_url,
                    ]
                )
                self.assertEqual(code, 1)
                self.assertIn(expected_reason, stdout)
                self.assert_no_unexpected_leak(
                    stdout + stderr, FAKE_SECRET
                )

    def test_other_http_status_fails(self):
        for status in (403, 500):
            with self.subTest(status=status):
                server = self.start_server(
                    status=status,
                    content_type="application/json",
                    body=json.dumps({"secret": FAKE_SECRET}).encode(),
                )
                code, stdout, stderr = self.run_main(
                    [
                        "--skip-systemd",
                        "--skip-db",
                        "--base-url",
                        server.base_url,
                    ]
                )
                self.assertEqual(code, 1)
                self.assertIn(f"got HTTP {status}", stdout)
                self.assert_no_unexpected_leak(
                    stdout + stderr, FAKE_SECRET
                )

    def test_connection_refused_fails_with_static_message(self):
        port = unused_port()
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--skip-db",
                "--base-url",
                f"http://127.0.0.1:{port}",
                "--timeout",
                "0.5",
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "[FAIL] opencode_health: opencode health request failed or timed out",
            stdout,
        )
        self.assert_no_unexpected_leak(
            stdout + stderr,
            "127.0.0.1",
            str(port),
            "Connection refused",
            "URLError",
        )

    def test_non_loopback_and_bad_base_urls_are_rejected_with_exit_2(self):
        rejected = [
            "http://example.com:4096",
            "https://192.168.1.20:4096",
            "http://user:pass@127.0.0.1:4096",
            "http://127.0.0.1:4096?query=1",
            "http://127.0.0.1:4096#fragment",
            "ftp://127.0.0.1:4096",
            "http://127.0.0.1:99999",
            "",
        ]
        for base_url in rejected:
            with self.subTest(base_url=base_url):
                code, stdout, stderr = self.run_main(
                    [
                        "--skip-systemd",
                        "--skip-db",
                        "--base-url",
                        base_url,
                    ]
                )
                self.assertEqual(code, 2)
                self.assertEqual(stdout, "")
                self.assertEqual(stderr.count("error:"), 1)
                for forbidden in (
                    "example.com",
                    "192.168.1.20",
                    "user:pass",
                    "query=1",
                    "#fragment",
                ):
                    self.assertNotIn(forbidden, stderr)


class SystemdHybridTests(HealthCheckTestBase):
    def run_with_states(self, extra_args=None, **states):
        server = self.start_server()
        self.patch_systemd(**states)
        args = ["--skip-db", "--base-url", server.base_url]
        if extra_args:
            args.extend(extra_args)
        return self.run_main(args)

    def test_expected_hybrid_state_passes(self):
        code, stdout, stderr = self.run_with_states()
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["opencode_service"][0], "PASS")
        self.assertEqual(parsed["ghost_linkd_enabled"][0], "PASS")
        self.assertEqual(parsed["bridge_service"][0], "PASS")
        self.assertEqual(parsed["hybrid_pollers"][0], "PASS")
        self.assertEqual(parsed["opencode_health"][0], "PASS")
        for line in stdout.strip().splitlines():
            self.assertRegex(
                line,
                r"^\[(PASS|WARN|FAIL|SKIP)\] [a-z0-9_]+: .+$",
            )

    def test_opencode_service_must_be_active_and_enabled(self):
        cases = [
            ("inactive", "enabled"),
            ("active", "disabled"),
            ("failed", "enabled"),
        ]
        for active, enabled in cases:
            with self.subTest(active=active, enabled=enabled):
                code, stdout, stderr = self.run_with_states(
                    opencode_active=active, opencode_enabled=enabled
                )
                self.assertEqual(code, 1)
                self.assertEqual(
                    self.statuses(stdout)["opencode_service"][0], "FAIL"
                )

    def test_ghost_linkd_enabled_fails(self):
        code, stdout, stderr = self.run_with_states(daemon_enabled="enabled")
        self.assertEqual(code, 1)
        self.assertEqual(self.statuses(stdout)["ghost_linkd_enabled"][0], "FAIL")
        self.assertIn(
            "[FAIL] ghost_linkd_enabled: expected ghost-linkd.service disabled",
            stdout,
        )

    def test_both_pollers_active_fails(self):
        code, stdout, stderr = self.run_with_states(
            daemon_active="active", bridge_active="active"
        )
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["bridge_service"][0], "PASS")
        self.assertEqual(parsed["hybrid_pollers"][0], "FAIL")
        self.assertIn("token polling conflict", parsed["hybrid_pollers"][1])

    def test_manual_daemon_window_warns_but_does_not_fail(self):
        code, stdout, stderr = self.run_with_states(
            daemon_active="active", bridge_active="inactive"
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["bridge_service"][0], "WARN")
        self.assertEqual(parsed["hybrid_pollers"][0], "WARN")
        self.assertIn("manual ghost-linkd.service window", stdout)
        self.assertNotIn("[FAIL]", stdout)

    def test_no_poller_warns_but_does_not_fail(self):
        code, stdout, stderr = self.run_with_states(
            daemon_active="inactive", bridge_active="inactive"
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["bridge_service"][0], "WARN")
        self.assertEqual(parsed["hybrid_pollers"][0], "WARN")
        self.assertIn("no bot poller active", stdout)
        self.assertNotIn("[FAIL]", stdout)

    def test_skip_bridge_skips_bridge_and_hybrid_checks(self):
        code, stdout, stderr = self.run_with_states(
            extra_args=["--skip-bridge"],
            daemon_active="active",
            bridge_active="active",
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["bridge_service"][0], "SKIP")
        self.assertEqual(parsed["hybrid_pollers"][0], "SKIP")

    def test_unavailable_user_bus_skips_bridge_without_failing(self):
        code, stdout, stderr = self.run_with_states(bridge_active=None)
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["bridge_service"][0], "SKIP")
        self.assertEqual(parsed["hybrid_pollers"][0], "SKIP")
        self.assertIn("user systemd bus unavailable", stdout)

    def test_skip_systemd_skips_all_systemd_checks(self):
        server = self.start_server()
        with mock.patch.object(
            health_check,
            "query_systemd_state",
            side_effect=AssertionError("systemd must not be queried"),
        ):
            code, stdout, stderr = self.run_main(
                [
                    "--skip-systemd",
                    "--skip-db",
                    "--base-url",
                    server.base_url,
                ]
            )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        for name in (
            "opencode_service",
            "ghost_linkd_enabled",
            "bridge_service",
            "hybrid_pollers",
        ):
            self.assertEqual(parsed[name][0], "SKIP")


class SystemdCutoverTests(HealthCheckTestBase):
    def patch_cutover_systemd(
        self,
        *,
        opencode_active="active",
        opencode_enabled="enabled",
        daemon_active="active",
        daemon_enabled="enabled",
        bridge_active="inactive",
        bridge_enabled="disabled",
    ):
        states = {
            ("opencode.service", "is-active", False): opencode_active,
            ("opencode.service", "is-enabled", False): opencode_enabled,
            ("ghost-linkd.service", "is-active", False): daemon_active,
            ("ghost-linkd.service", "is-enabled", False): daemon_enabled,
            (
                "ghostlink-telegram-bridge.service",
                "is-active",
                True,
            ): bridge_active,
            (
                "ghostlink-telegram-bridge.service",
                "is-enabled",
                True,
            ): bridge_enabled,
        }
        calls = []

        def fake(unit, verb, *, user=False, timeout=None):
            calls.append((unit, verb, user))
            return states.get((unit, verb, user))

        patcher = mock.patch.object(
            health_check, "query_systemd_state", side_effect=fake
        )
        patcher.start()
        self.addCleanup(patcher.stop)
        return calls

    def run_cutover(self, extra_args=None, **states):
        server = self.start_server()
        self.patch_cutover_systemd(**states)
        args = [
            "--mode",
            "cutover",
            "--skip-db",
            "--base-url",
            server.base_url,
        ]
        if extra_args:
            args.extend(extra_args)
        return self.run_main(args)

    def test_cutover_all_green_with_schema_10_passes_json(self):
        server = self.start_server(
            body=json.dumps({"marker": FAKE_SECRET}).encode()
        )
        self.patch_cutover_systemd()
        db_path = Path(self.tempdir.name) / "state.db"
        self.create_db(
            db_path,
            schema=10,
            clean_shutdown=0,
            metadata={"inbox": ['{"kind":"photo","mime":"image/jpeg"}']},
        )
        code, stdout, stderr = self.run_main(
            [
                "--mode",
                "cutover",
                "--json",
                "--db",
                str(db_path),
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        payload = json.loads(stdout)
        self.assertEqual(
            set(payload), {"ok", "failures", "warnings", "checks"}
        )
        self.assertIs(payload["ok"], True)
        self.assertEqual(payload["failures"], 0)
        self.assertEqual(payload["warnings"], 0)
        checks = {check["name"]: check for check in payload["checks"]}
        self.assertEqual(
            set(checks),
            {
                "opencode_service",
                "ghost_linkd_service",
                "bridge_service",
                "single_poller",
                "opencode_health",
                "db_readonly",
                "db_schema",
                "db_v10_tables",
                "db_quick_check",
                "db_clean_shutdown",
                "db_active_runs",
                "db_outbox",
                "db_attachment_metadata",
            },
        )
        for name, check in checks.items():
            self.assertEqual(check["status"], "PASS", name)
            self.assertEqual(set(check), {"name", "status", "detail"})
        self.assertEqual(
            checks["ghost_linkd_service"]["detail"],
            "ghost-linkd.service active and enabled",
        )
        self.assertEqual(
            checks["bridge_service"]["detail"],
            "ghostlink-telegram-bridge.service inactive and disabled",
        )
        self.assertEqual(
            checks["single_poller"]["detail"],
            "ghost-linkd.service active; bridge inactive (sole poller)",
        )
        self.assertEqual(
            checks["db_clean_shutdown"]["detail"],
            "clean_shutdown consistent with ghost-linkd.service state",
        )
        self.assertIn(
            "schema version 10 matches expected",
            checks["db_schema"]["detail"],
        )
        self.assert_no_unexpected_leak(
            stdout + stderr,
            FAKE_SECRET,
            str(db_path),
            server.base_url,
            str(server.port),
            "127.0.0.1",
            "systemctl",
            "Traceback",
        )

    def test_daemon_must_be_active_and_enabled(self):
        cases = [
            ("inactive", "disabled"),
            ("inactive", "enabled"),
            ("active", "disabled"),
        ]
        for daemon_active, daemon_enabled in cases:
            with self.subTest(
                daemon_active=daemon_active,
                daemon_enabled=daemon_enabled,
            ):
                code, stdout, stderr = self.run_cutover(
                    daemon_active=daemon_active,
                    daemon_enabled=daemon_enabled,
                )
                self.assertEqual(code, 1)
                parsed = self.statuses(stdout)
                self.assertEqual(
                    parsed["ghost_linkd_service"],
                    (
                        "FAIL",
                        "expected ghost-linkd.service active and enabled",
                    ),
                )
                self.assertEqual(parsed["opencode_service"][0], "PASS")
                self.assertNotIn("Traceback", stdout + stderr)

    def test_bridge_active_fails_and_conflicts_with_active_daemon(self):
        code, stdout, stderr = self.run_cutover(
            bridge_active="active", bridge_enabled="disabled"
        )
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["ghost_linkd_service"][0], "PASS")
        self.assertEqual(parsed["bridge_service"][0], "FAIL")
        self.assertIn("observed active", parsed["bridge_service"][1])
        self.assertEqual(parsed["single_poller"][0], "FAIL")
        self.assertIn(
            "token polling conflict", parsed["single_poller"][1]
        )
        self.assertNotIn("Traceback", stdout + stderr)

    def test_bridge_enabled_while_inactive_fails(self):
        code, stdout, stderr = self.run_cutover(
            bridge_active="inactive", bridge_enabled="enabled"
        )
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["ghost_linkd_service"][0], "PASS")
        self.assertEqual(parsed["bridge_service"][0], "FAIL")
        self.assertIn("observed enabled", parsed["bridge_service"][1])
        self.assertEqual(parsed["single_poller"][0], "PASS")
        self.assertEqual(
            parsed["single_poller"][1],
            "ghost-linkd.service active; bridge inactive (sole poller)",
        )

    def test_bridge_active_and_enabled_fails_with_both_static_reasons(self):
        code, stdout, stderr = self.run_cutover(
            bridge_active="active", bridge_enabled="enabled"
        )
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["bridge_service"][0], "FAIL")
        self.assertIn(
            "observed active and enabled", parsed["bridge_service"][1]
        )
        self.assertEqual(parsed["single_poller"][0], "FAIL")
        self.assertIn(
            "token polling conflict", parsed["single_poller"][1]
        )

    def test_daemon_inactive_with_active_bridge_warns_fallback(self):
        code, stdout, stderr = self.run_cutover(
            daemon_active="inactive",
            daemon_enabled="disabled",
            bridge_active="active",
            bridge_enabled="disabled",
        )
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["ghost_linkd_service"][0], "FAIL")
        self.assertEqual(parsed["bridge_service"][0], "FAIL")
        self.assertEqual(parsed["single_poller"][0], "WARN")
        self.assertIn("fallback bridge active", parsed["single_poller"][1])
        self.assertIn("not sole poller", parsed["single_poller"][1])
        self.assertNotEqual(parsed["single_poller"][0], "FAIL")

    def test_neither_poller_active_fails_daemon_and_warns_no_poller(self):
        code, stdout, stderr = self.run_cutover(
            daemon_active="inactive",
            daemon_enabled="disabled",
            bridge_active="inactive",
            bridge_enabled="disabled",
        )
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["ghost_linkd_service"][0], "FAIL")
        self.assertEqual(parsed["bridge_service"][0], "PASS")
        self.assertEqual(parsed["single_poller"][0], "WARN")
        self.assertIn("no bot poller active", parsed["single_poller"][1])
        self.assertNotIn("Traceback", stdout + stderr)

    def test_unavailable_bridge_user_bus_skips_without_failing(self):
        cases = [
            {"bridge_active": None, "bridge_enabled": None},
            {"bridge_active": "inactive", "bridge_enabled": None},
            {"bridge_active": None, "bridge_enabled": "disabled"},
        ]
        for states in cases:
            with self.subTest(states=states):
                code, stdout, stderr = self.run_cutover(**states)
                self.assertEqual(code, 0, stderr)
                parsed = self.statuses(stdout)
                self.assertEqual(
                    parsed["bridge_service"],
                    (
                        "SKIP",
                        "user systemd bus unavailable for bridge state",
                    ),
                )
                self.assertEqual(
                    parsed["single_poller"],
                    ("SKIP", "bridge state unavailable"),
                )
                self.assertNotIn("Traceback", stdout + stderr)

    def test_skip_bridge_skips_bridge_and_single_poller(self):
        code, stdout, stderr = self.run_cutover(
            extra_args=["--skip-bridge"],
            bridge_active="active",
            bridge_enabled="enabled",
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(
            parsed["bridge_service"], ("SKIP", "bridge check skipped")
        )
        self.assertEqual(
            parsed["single_poller"], ("SKIP", "bridge check skipped")
        )
        self.assertEqual(parsed["ghost_linkd_service"][0], "PASS")
        self.assertNotIn("[FAIL]", stdout)

    def test_skip_systemd_skips_all_cutover_systemd_checks(self):
        server = self.start_server()
        with mock.patch.object(
            health_check,
            "query_systemd_state",
            side_effect=AssertionError("systemd must not be queried"),
        ):
            code, stdout, stderr = self.run_main(
                [
                    "--mode",
                    "cutover",
                    "--skip-systemd",
                    "--skip-db",
                    "--base-url",
                    server.base_url,
                ]
            )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        for name in (
            "opencode_service",
            "ghost_linkd_service",
            "bridge_service",
            "single_poller",
        ):
            self.assertEqual(
                parsed[name], ("SKIP", "systemd checks skipped"), name
            )
        self.assertNotIn("ghost_linkd_enabled", stdout)
        self.assertNotIn("hybrid_pollers", stdout)

    def test_expected_schema_9_still_supported_in_cutover(self):
        server = self.start_server()
        self.patch_cutover_systemd()
        db_path = Path(self.tempdir.name) / "state.db"
        self.create_db(
            db_path,
            schema=9,
            clean_shutdown=0,
            with_v10_tables=False,
        )
        code, stdout, stderr = self.run_main(
            [
                "--mode",
                "cutover",
                "--expected-schema",
                "9",
                "--db",
                str(db_path),
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(
            parsed["db_schema"], ("PASS", "schema version 9 matches expected")
        )
        self.assertEqual(parsed["db_v10_tables"][0], "SKIP")
        self.assertEqual(parsed["db_clean_shutdown"][0], "PASS")
        self.assertEqual(parsed["single_poller"][0], "PASS")

    def test_cutover_help_and_invalid_mode(self):
        parser = health_check.build_parser()
        help_text = parser.format_help()
        self.assertIn("--mode", help_text)
        self.assertIn("{hybrid,cutover}", help_text)
        self.assertIn("--mode cutover", help_text)
        self.assertEqual(parser.parse_args([]).mode, "hybrid")
        self.assertEqual(
            parser.parse_args(["--mode", "cutover"]).mode, "cutover"
        )
        code, stdout, stderr = self.run_main(
            ["--mode", "bogus", "--skip-systemd", "--skip-db"]
        )
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertNotEqual(stderr, "")
        self.assertIn("invalid choice", stderr)

    def test_cutover_output_is_static_and_sanitized(self):
        raw_state_marker = "RAW_SYSTEMD_STATE_MARKER"
        server = self.start_server(
            body=json.dumps({"marker": FAKE_SECRET}).encode()
        )
        db_path = Path(self.tempdir.name) / f"{FAKE_SECRET}.db"
        self.patch_cutover_systemd(
            opencode_active="inactive",
            opencode_enabled="disabled",
            daemon_active=f"failed {raw_state_marker}",
            daemon_enabled=f"enabled {raw_state_marker}",
            bridge_active=f"active {raw_state_marker}",
            bridge_enabled="enabled",
        )
        code, stdout, stderr = self.run_main(
            [
                "--mode",
                "cutover",
                "--db",
                str(db_path),
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        for line in stdout.strip().splitlines():
            self.assertRegex(
                line,
                r"^\[(PASS|WARN|FAIL|SKIP)\] [a-z0-9_]+: .+$",
            )
        self.assert_no_unexpected_leak(
            stdout + stderr,
            FAKE_SECRET,
            raw_state_marker,
            str(db_path),
            server.base_url,
            str(server.port),
            "127.0.0.1",
            "http://",
            "systemctl",
            "Traceback",
        )


class DatabaseTests(HealthCheckTestBase):
    def setUp(self):
        super().setUp()
        self.server = self.start_server()
        self.db_path = Path(self.tempdir.name) / "state.db"

    def run_with_db(self, extra_args=None, **systemd_states):
        self.patch_systemd(**systemd_states)
        args = [
            "--db",
            str(self.db_path),
            "--base-url",
            self.server.base_url,
        ]
        if extra_args:
            args.extend(extra_args)
        return self.run_main(args)

    def test_clean_db_with_metadata_passes_and_is_not_modified(self):
        self.create_db(
            self.db_path,
            schema=10,
            clean_shutdown=1,
            active_runs=0,
            outbox_pending=0,
            metadata={
                "inbox": ['{"kind":"photo","mime":"image/jpeg"}'],
                "pending_actions": ['{"kind":"photo","size":10}'],
                "queued_prompts": ['{"kind":"document","mime":"image/png"}'],
            },
        )
        before = self.db_path.read_bytes()
        code, stdout, stderr = self.run_with_db()
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        parsed = self.statuses(stdout)
        for name in (
            "db_readonly",
            "db_schema",
            "db_v10_tables",
            "db_quick_check",
            "db_clean_shutdown",
            "db_active_runs",
            "db_outbox",
            "db_attachment_metadata",
        ):
            self.assertEqual(parsed[name][0], "PASS", name)
        self.assertIn("schema version 10 matches expected", stdout)
        self.assertIn(
            "attachment metadata rows: 3; base64/data URL patterns: 0",
            stdout,
        )
        self.assertEqual(self.db_path.read_bytes(), before)

    def test_expected_schema_9_transition_skips_v10_tables_check(self):
        self.create_db(
            self.db_path,
            schema=9,
            clean_shutdown=1,
            with_v10_tables=False,
        )
        code, stdout, stderr = self.run_with_db(
            extra_args=["--skip-systemd", "--expected-schema", "9"]
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(
            parsed["db_schema"], ("PASS", "schema version 9 matches expected")
        )
        self.assertEqual(parsed["db_v10_tables"][0], "SKIP")
        self.assertEqual(parsed["db_attachment_metadata"][0], "PASS")

    def test_schema_10_missing_v10_tables_fail_without_leaking_path(self):
        cases = [
            ("all", list(health_check._V10_TABLES)),
            ("one", ["session_aliases"]),
        ]
        for label, missing_tables in cases:
            with self.subTest(label=label):
                self.setUp()
                self.create_db(self.db_path, schema=10, clean_shutdown=1)
                connection = sqlite3.connect(self.db_path)
                try:
                    for table in missing_tables:
                        connection.execute(f"DROP TABLE {table}")
                    connection.commit()
                finally:
                    connection.close()
                code, stdout, stderr = self.run_with_db(
                    extra_args=["--skip-systemd"]
                )
                self.assertEqual(code, 1)
                parsed = self.statuses(stdout)
                self.assertEqual(parsed["db_schema"][0], "PASS")
                self.assertEqual(parsed["db_v10_tables"][0], "FAIL")
                self.assertIn(
                    "required v10 tables missing",
                    parsed["db_v10_tables"][1],
                )
                self.assertNotIn("Traceback", stdout + stderr)
                self.assert_no_unexpected_leak(
                    stdout + stderr,
                    str(self.db_path),
                    "state.db",
                    "sqlite_master",
                )

    def test_schema_mismatch_and_missing_attachment_columns_fail_gracefully(self):
        self.create_db(
            self.db_path,
            schema=8,
            clean_shutdown=1,
            with_attachment_columns=False,
        )
        code, stdout, stderr = self.run_with_db(extra_args=["--skip-systemd"])
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["db_schema"][0], "FAIL")
        self.assertIn("expected 10, found 8", parsed["db_schema"][1])
        self.assertEqual(parsed["db_attachment_metadata"][0], "FAIL")
        self.assertIn("attachment metadata columns unavailable", stdout)
        self.assertNotIn("Traceback", stdout + stderr)
        self.assertNotIn(str(self.db_path), stdout + stderr)

    def test_clean_shutdown_mismatch_fails_with_systemd_check(self):
        cases = [
            ("inactive", 0),
            ("active", 1),
        ]
        for daemon_active, marker in cases:
            with self.subTest(daemon_active=daemon_active, marker=marker):
                self.setUp()
                self.create_db(
                    self.db_path,
                    schema=10,
                    clean_shutdown=marker,
                    metadata={},
                )
                code, stdout, stderr = self.run_with_db(
                    daemon_active=daemon_active, bridge_active="inactive"
                )
                self.assertEqual(code, 1)
                parsed = self.statuses(stdout)
                self.assertEqual(parsed["db_clean_shutdown"][0], "FAIL")
                self.assertIn("clean_shutdown mismatch", stdout)

    def test_clean_shutdown_matches_active_daemon(self):
        self.create_db(self.db_path, schema=10, clean_shutdown=0)
        code, stdout, stderr = self.run_with_db(
            daemon_active="active", bridge_active="inactive"
        )
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["db_clean_shutdown"][0], "PASS")
        self.assertEqual(parsed["hybrid_pollers"][0], "WARN")

    def test_skip_systemd_accepts_clean_shutdown_zero_and_one(self):
        for marker in (0, 1):
            with self.subTest(marker=marker):
                self.setUp()
                self.create_db(
                    self.db_path, schema=10, clean_shutdown=marker
                )
                code, stdout, stderr = self.run_with_db(
                    extra_args=["--skip-systemd"]
                )
                self.assertEqual(code, 0, stderr)
                self.assertEqual(
                    self.statuses(stdout)["db_clean_shutdown"][0],
                    "PASS",
                )

    def test_quick_check_failure_fails_gracefully(self):
        self.create_db(self.db_path, schema=10, clean_shutdown=1)
        connection = sqlite3.connect(self.db_path)
        try:
            connection.execute(
                "CREATE TABLE bulk (id INTEGER PRIMARY KEY, v TEXT NOT NULL)"
            )
            connection.executemany(
                "INSERT INTO bulk(v) VALUES (?)", [("x" * 100,)] * 200
            )
            connection.commit()
            page_size = int(
                connection.execute("PRAGMA page_size").fetchone()[0]
            )
            rootpage = int(
                connection.execute(
                    "SELECT rootpage FROM sqlite_master WHERE name = 'bulk'"
                ).fetchone()[0]
            )
        finally:
            connection.close()
        data = bytearray(self.db_path.read_bytes())
        offset = (rootpage - 1) * page_size + 10
        self.assertGreater(len(data), offset + 32)
        data[offset : offset + 32] = b"\xff" * 32
        self.db_path.write_bytes(bytes(data))

        code, stdout, stderr = self.run_with_db(extra_args=["--skip-systemd"])
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["db_quick_check"][0], "FAIL")
        self.assertIn("quick_check", parsed["db_quick_check"][1])
        self.assertNotIn("Traceback", stdout + stderr)

    def test_missing_db_fails_safely_without_creating_file(self):
        missing = Path(self.tempdir.name) / "missing.db"
        self.patch_systemd()
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--db",
                str(missing),
                "--base-url",
                self.server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "[FAIL] db_readonly: database missing, unreadable, or corrupt",
            stdout,
        )
        self.assertFalse(missing.exists())
        self.assert_no_unexpected_leak(
            stdout + stderr, str(missing), "missing.db", "OperationalError"
        )

    def test_directory_as_db_fails_safely_without_leaking_path(self):
        directory = Path(self.tempdir.name) / "not-a-db"
        directory.mkdir()
        self.patch_systemd()
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--db",
                str(directory),
                "--base-url",
                self.server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn("[FAIL] db_readonly:", stdout)
        self.assert_no_unexpected_leak(
            stdout + stderr, str(directory), "not-a-db"
        )

    @unittest.skipIf(os.geteuid() == 0, "chmod 000 is readable by root")
    def test_chmod_unreadable_db_fails_safely(self):
        self.create_db(self.db_path, schema=10, clean_shutdown=1)
        os.chmod(self.db_path, 0)
        self.addCleanup(lambda: os.chmod(self.db_path, 0o600))
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--db",
                str(self.db_path),
                "--base-url",
                self.server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        self.assertIn("[FAIL] db_readonly:", stdout)
        self.assert_no_unexpected_leak(stdout + stderr, str(self.db_path))

    def test_attachment_metadata_leaks_fail_without_dumping_content(self):
        leaks = [
            f'{{"file_id":"{FAKE_SECRET}","payload":"base64_{FAKE_SECRET}"}}',
            f'{{"file_id":"{FAKE_SECRET}","url":"DATA:IMAGE/PNG;{FAKE_SECRET}"}}',
            f'{{"file_id":"{FAKE_SECRET}","url":"Data:text/plain,{FAKE_SECRET}"}}',
        ]
        for table_name in ("inbox", "pending_actions", "queued_prompts"):
            for leak in leaks:
                with self.subTest(table=table_name, leak=leak[:20]):
                    self.setUp()
                    self.create_db(
                        self.db_path,
                        schema=10,
                        clean_shutdown=1,
                        metadata={table_name: [leak]},
                    )
                    code, stdout, stderr = self.run_with_db(
                        extra_args=["--skip-systemd"]
                    )
                    self.assertEqual(code, 1)
                    parsed = self.statuses(stdout)
                    self.assertEqual(
                        parsed["db_attachment_metadata"][0], "FAIL"
                    )
                    self.assertIn(
                        "base64/data URL patterns: 1",
                        parsed["db_attachment_metadata"][1],
                    )
                    self.assert_no_unexpected_leak(
                        stdout + stderr,
                        FAKE_SECRET,
                        "file_id",
                        leak,
                    )

    def test_active_runs_and_pending_outbox_only_warn(self):
        self.create_db(
            self.db_path,
            schema=10,
            clean_shutdown=1,
            active_runs=2,
            outbox_pending=3,
        )
        code, stdout, stderr = self.run_with_db(extra_args=["--skip-systemd"])
        self.assertEqual(code, 0, stderr)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["db_active_runs"], ("WARN", "active runs: 2"))
        self.assertEqual(
            parsed["db_outbox"], ("WARN", "outbox pending/sending: 3")
        )
        self.assertNotIn("[FAIL]", stdout)

    def test_missing_runtime_state_marker_fails_gracefully(self):
        self.create_db(
            self.db_path,
            schema=10,
            clean_shutdown=None,
        )
        code, stdout, stderr = self.run_with_db(extra_args=["--skip-systemd"])
        self.assertEqual(code, 1)
        parsed = self.statuses(stdout)
        self.assertEqual(parsed["db_clean_shutdown"][0], "FAIL")
        self.assertIn("clean_shutdown", parsed["db_clean_shutdown"][1])
        self.assertNotIn("Traceback", stdout + stderr)


class JsonAndSafetyTests(HealthCheckTestBase):
    def setUp(self):
        super().setUp()
        self.server = self.start_server(
            body=json.dumps({"marker": FAKE_SECRET}).encode()
        )
        self.db_path = Path(self.tempdir.name) / "state.db"

    def test_json_payload_is_stable_valid_and_secret_free(self):
        connection = sqlite3.connect(self.db_path)
        try:
            connection.executescript(
                """
                CREATE TABLE chat_settings (
                    chat_id INTEGER PRIMARY KEY,
                    mode TEXT NOT NULL DEFAULT 'pult'
                        CHECK(mode IN ('pult','bridge')),
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE session_aliases (
                    id INTEGER PRIMARY KEY,
                    chat_id INTEGER NOT NULL,
                    project_name TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    alias TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    UNIQUE(chat_id, alias),
                    UNIQUE(chat_id, session_id)
                );
                CREATE TABLE bridge_cursors (
                    chat_id INTEGER NOT NULL,
                    session_id TEXT NOT NULL,
                    last_message_id TEXT,
                    last_created INTEGER,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY(chat_id, session_id)
                );
                CREATE TABLE runs (id INTEGER PRIMARY KEY, status TEXT NOT NULL);
                CREATE TABLE outbox (id INTEGER PRIMARY KEY, status TEXT NOT NULL);
                CREATE TABLE runtime_state (
                    key TEXT PRIMARY KEY, value INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE inbox (
                    id INTEGER PRIMARY KEY, attachment_json TEXT NULL
                );
                CREATE TABLE pending_actions (
                    id INTEGER PRIMARY KEY, attachment_json TEXT NULL
                );
                CREATE TABLE queued_prompts (
                    id INTEGER PRIMARY KEY, attachment_json TEXT NULL
                );
                INSERT INTO runtime_state(key, value, updated_at)
                    VALUES ('clean_shutdown', 1, 0);
                """
            )
            connection.execute(
                "INSERT INTO inbox(attachment_json) VALUES (?)",
                (json.dumps({"file_id": FAKE_SECRET}),),
            )
            connection.execute("PRAGMA user_version = 10")
            connection.commit()
        finally:
            connection.close()
        self.patch_systemd()
        code, stdout, stderr = self.run_main(
            [
                "--json",
                "--db",
                str(self.db_path),
                "--base-url",
                self.server.base_url,
            ]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        payload = json.loads(stdout)
        self.assertEqual(
            set(payload), {"ok", "failures", "warnings", "checks"}
        )
        self.assertIs(payload["ok"], True)
        self.assertEqual(payload["failures"], 0)
        self.assertEqual(payload["warnings"], 0)
        self.assertIsInstance(payload["checks"], list)
        for check in payload["checks"]:
            self.assertEqual(set(check), {"name", "status", "detail"})
            self.assertIn(
                check["status"], {"PASS", "WARN", "FAIL", "SKIP"}
            )
            self.assertIsInstance(check["name"], str)
            self.assertIsInstance(check["detail"], str)
        combined = stdout + stderr
        self.assert_no_unexpected_leak(
            combined,
            FAKE_SECRET,
            str(self.db_path),
            self.server.base_url,
            str(self.server.port),
        )

    def test_json_failure_counts_and_missing_db_path_are_safe(self):
        missing = Path(self.tempdir.name) / f"{FAKE_SECRET}.db"
        self.patch_systemd()
        code, stdout, stderr = self.run_main(
            [
                "--json",
                "--skip-systemd",
                "--db",
                str(missing),
                "--base-url",
                self.server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        payload = json.loads(stdout)
        self.assertIs(payload["ok"], False)
        self.assertGreaterEqual(payload["failures"], 1)
        self.assertIsInstance(payload["warnings"], int)
        self.assertIn(
            "FAIL",
            {check["status"] for check in payload["checks"]},
        )
        self.assert_no_unexpected_leak(
            stdout + stderr, FAKE_SECRET, str(missing)
        )

    def test_human_output_has_only_static_lines_and_no_secrets(self):
        self.patch_systemd(
            daemon_active="inactive",
            bridge_active="inactive",
            daemon_enabled="enabled",
        )
        code, stdout, stderr = self.run_main(
            [
                "--skip-db",
                "--base-url",
                self.server.base_url,
            ]
        )
        self.assertEqual(code, 1)
        for line in stdout.strip().splitlines():
            self.assertRegex(
                line,
                r"^\[(PASS|WARN|FAIL|SKIP)\] [a-z0-9_]+: .+$",
            )
        self.assert_no_unexpected_leak(
            stdout + stderr,
            FAKE_SECRET,
            str(self.server.port),
            "127.0.0.1",
            "http://",
        )


class CliTests(HealthCheckTestBase):
    def test_help_lists_options_exit_codes_and_read_only_behavior(self):
        help_text = health_check.build_parser().format_help()
        for option in (
            "--base-url",
            "--db",
            "--expected-schema",
            "--skip-systemd",
            "--skip-bridge",
            "--json",
            "--timeout",
        ):
            self.assertIn(option, help_text)
        self.assertIn("http://127.0.0.1:4096", help_text)
        self.assertIn("default 10", help_text)
        self.assertIn("db_v10_tables", help_text)
        self.assertIn("rollback/transition", help_text)
        self.assertIn("exit codes", help_text)
        self.assertIn("Read-only", help_text)
        self.assertIn("mode=ro", help_text)

        self.assertTrue(os.access(SCRIPT_PATH, os.X_OK))
        completed = subprocess.run(
            [str(SCRIPT_PATH), "--help"],
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertIn("--base-url", completed.stdout)
        self.assertIn("--json", completed.stdout)

    def test_invalid_timeout_schema_and_conflicting_db_flags_exit_2(self):
        cases = [
            ["--timeout", "0"],
            ["--timeout", "-1"],
            ["--timeout", "not-a-number"],
            ["--expected-schema", "-1"],
            ["--expected-schema", "not-a-number"],
            ["--db", "some.db", "--skip-db"],
        ]
        for args in cases:
            with self.subTest(args=args):
                code, stdout, stderr = self.run_main(
                    ["--skip-systemd", *args]
                )
                self.assertEqual(code, 2)
                self.assertEqual(stdout, "")
                self.assertNotEqual(stderr, "")

    def test_skip_db_flag_runs_without_database_checks(self):
        server = self.start_server()
        code, stdout, stderr = self.run_main(
            [
                "--skip-systemd",
                "--skip-db",
                "--base-url",
                server.base_url,
            ]
        )
        self.assertEqual(code, 0, stderr)
        self.assertNotIn("db_", stdout)
        self.assertIn("[PASS] opencode_health:", stdout)


if __name__ == "__main__":
    unittest.main()
