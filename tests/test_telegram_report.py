"""Stdlib tests for scripts/telegram-report.py using a loopback mock Bot API."""

import contextlib
import http.server
import importlib.util
import io
import json
import os
import socket
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
SCRIPT_PATH = ROOT / "scripts" / "telegram-report.py"
FAKE_TOKEN = "test-bot-token-not-real"
FAKE_CHAT_ID = 424242

spec = importlib.util.spec_from_file_location("telegram_report_under_test", SCRIPT_PATH)
telegram_report = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = telegram_report
spec.loader.exec_module(telegram_report)


class RecordedRequest:
    def __init__(self, method, path, headers, body):
        self.method = method
        self.path = path
        self.headers = headers
        self.body = body


class MockTelegramServer:
    def __init__(self):
        self.requests = []
        self.status = 200
        self.response_body = b'{"ok": true, "result": {}}'
        handler = self._make_handler()
        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)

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
            def do_POST(self):
                length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(length)
                server.requests.append(
                    RecordedRequest(
                        method=self.command,
                        path=self.path,
                        headers={key: value for key, value in self.headers.items()},
                        body=body,
                    )
                )
                self.send_response(server.status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(server.response_body)))
                self.end_headers()
                self.wfile.write(server.response_body)

            def log_message(self, format, *args):
                pass

        return Handler


def strip_tags(html_text):
    atoms = telegram_report.tokenize_html(html_text)
    return "".join(atom.raw for atom in atoms if atom.kind not in {"open", "close"})


def unused_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class TelegramReportTestBase(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.addCleanup(self.tempdir.cleanup)
        self.token_file = Path(self.tempdir.name) / "token"
        self.token_file.write_text(FAKE_TOKEN, encoding="utf-8")
        self.env_patch = mock.patch.dict(
            os.environ,
            {
                "GHOSTLINK_TELEGRAM_TOKEN_FILE": str(self.token_file),
                "GHOSTLINK_REPORT_CHAT_ID": str(FAKE_CHAT_ID),
                "GHOSTLINK_TELEGRAM_API_BASE": f"http://127.0.0.1:{unused_port()}",
            },
            clear=False,
        )
        self.env_patch.start()
        self.addCleanup(self.env_patch.stop)

    def run_main(self, args, stdin=None):
        stdout = io.StringIO()
        stderr = io.StringIO()
        original_stdin = sys.stdin
        if stdin is not None:
            sys.stdin = io.StringIO(stdin)
        try:
            with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                try:
                    code = telegram_report.main(args)
                except SystemExit as exc:
                    code = exc.code if isinstance(exc.code, int) else 1
        finally:
            sys.stdin = original_stdin
        return code, stdout.getvalue(), stderr.getvalue()

    def start_server(self):
        server = MockTelegramServer().start()
        self.addCleanup(server.stop)
        return server


class MappingTests(TelegramReportTestBase):
    def test_all_subtypes_map_to_category_and_emoji(self):
        expected = {
            "trace.ack": "🔍",
            "trace.note": "🔍",
            "trace.step": "🔍",
            "trace.progress": "🔍",
            "trace.debug": "🔍",
            "status.plan": "📊",
            "status.session": "📊",
            "status.service": "📊",
            "status.control": "📊",
            "report.answer": "📄",
            "report.result": "📄",
            "report.summary": "📄",
            "report.artifact": "📄",
            "report.milestone": "🏁",
            "question.choice": "❓",
            "question.input": "❓",
            "question.clarify": "❓",
            "question.confirm": "❓",
            "warning.soft": "⚠️",
            "warning.retry": "⚠️",
            "warning.action": "⚠️",
            "error.tool": "❌",
            "error.run": "❌",
            "error.system": "❌",
            "error.blocked": "❌",
            "security.permission": "🔒",
            "security.alert": "🔒",
            "security.blocked": "🔒",
        }
        for subtype, emoji in expected.items():
            with self.subTest(subtype=subtype):
                resolved = telegram_report.resolve_message_type(subtype)
                self.assertEqual(resolved.subtype, subtype)
                self.assertEqual(resolved.category, subtype.split(".", 1)[0])
                self.assertEqual(telegram_report.emoji_for(resolved), emoji)

    def test_bare_categories_use_documented_defaults(self):
        expected = {
            "trace": ("trace.step", "🔍"),
            "status": ("status.session", "📊"),
            "report": ("report.summary", "📄"),
            "question": ("question.choice", "❓"),
            "warning": ("warning.action", "⚠️"),
            "error": ("error.tool", "❌"),
            "security": ("security.alert", "🔒"),
        }
        for category, (subtype, emoji) in expected.items():
            with self.subTest(category=category):
                resolved = telegram_report.resolve_message_type(category)
                self.assertEqual(resolved.category, category)
                self.assertEqual(resolved.subtype, subtype)
                self.assertEqual(telegram_report.emoji_for(resolved), emoji)

    def test_type_and_priority_are_case_insensitive_and_defaulted(self):
        resolved = telegram_report.resolve_message_type("  RePoRt.MiLeStOnE ")
        self.assertEqual(resolved.category, "report")
        self.assertEqual(resolved.subtype, "report.milestone")
        self.assertEqual(telegram_report.emoji_for(resolved), "🏁")
        self.assertEqual(telegram_report.normalize_priority("p1"), "P1")
        parsed = telegram_report.build_parser().parse_args(["--plain", "hello"])
        self.assertEqual(parsed.type, "report.summary")
        self.assertEqual(parsed.priority, "P2")
        self.assertTrue(parsed.plain)
        self.assertFalse(parsed.silent)
        self.assertFalse(parsed.loud)
        self.assertFalse(parsed.dry_run)

    def test_help_and_module_describe_text_only_emoji_reports(self):
        help_text = telegram_report.build_parser().format_help()
        self.assertIn("emoji", help_text)
        self.assertIn("🔍", help_text)
        self.assertIn("🏁", help_text)
        self.assertIn("text-only", help_text)
        self.assertIn("sendMessage", help_text)
        docstring = telegram_report.__doc__ or ""
        self.assertIn("emoji", docstring)
        self.assertIn("sendMessage", docstring)

    def test_invalid_type_is_rejected_safely(self):
        for value in ("bogus", "report.unknown", "trace.", ""):
            with self.subTest(value=value):
                with self.assertRaises(telegram_report.ConfigError) as caught:
                    telegram_report.resolve_message_type(value)
                if value:
                    self.assertNotIn(value, str(caught.exception))

        code, stdout, stderr = self.run_main(["--type", "bogus", "hello"])
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("unknown message type", stderr)
        self.assertNotIn("bogus", stderr)
        self.assertNotIn(FAKE_TOKEN, stderr + stdout)
        self.assertNotIn(str(FAKE_CHAT_ID), stderr + stdout)

    def test_invalid_priority_is_rejected_safely(self):
        for value in ("P5", "5", "P", "P1x", ""):
            with self.subTest(value=value):
                with self.assertRaises(telegram_report.ConfigError):
                    telegram_report.normalize_priority(value)

        code, stdout, stderr = self.run_main(["--priority", "p9", "hello"])
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("priority must be one of", stderr)

    def test_silent_and_loud_are_mutually_exclusive(self):
        code, stdout, stderr = self.run_main(["--silent", "--loud", "hello"])
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("mutually exclusive", stderr)


class HtmlSplittingTests(unittest.TestCase):
    def assert_valid_chunks(self, original, chunks, first_limit, limit):
        self.assertTrue(chunks)
        for index, chunk in enumerate(chunks):
            with self.subTest(chunk_index=index, chunk=chunk):
                self.assertTrue(chunk)
                max_len = first_limit if index == 0 else limit
                self.assertLessEqual(telegram_report.utf16_length(chunk), max_len)
                telegram_report.tokenize_html(chunk)
        self.assertEqual(
            "".join(strip_tags(chunk) for chunk in chunks), strip_tags(original)
        )

    def test_split_closes_and_reopens_nested_tags(self):
        original = "<b><i>alpha beta gamma delta</i></b>"
        chunks = telegram_report.split_html_chunks(original, 25)
        self.assertGreater(len(chunks), 1)
        self.assert_valid_chunks(original, chunks, 25, 25)
        for chunk in chunks:
            self.assertTrue(chunk.startswith("<b><i>"))
            self.assertTrue(chunk.endswith("</i></b>"))

    def test_split_reopens_links_with_attributes_and_keeps_entities(self):
        link = '<a href="https://example.com/?a=1&amp;b=2">linked words here</a>'
        chunks = telegram_report.split_html_chunks(link, 58)
        self.assertGreater(len(chunks), 1)
        self.assert_valid_chunks(link, chunks, 58, 58)
        self.assertTrue(
            all(
                chunk.startswith('<a href="https://example.com/?a=1&amp;b=2">')
                for chunk in chunks
            )
        )

        entity_text = "<b>aaaaaaaaaa&amp;bbbbbbbbbb</b>"
        entity_chunks = telegram_report.split_html_chunks(entity_text, 25)
        self.assertGreater(len(entity_chunks), 1)
        self.assert_valid_chunks(entity_text, entity_chunks, 25, 25)
        self.assertEqual(
            sum(chunk.count("&amp;") for chunk in entity_chunks), 1
        )

    def test_split_prefers_paragraph_then_newline_then_space_then_hard_char(self):
        paragraph_chunks = telegram_report.split_html_chunks("aaa\n\nbbb\n\nccc", 8)
        self.assertEqual(paragraph_chunks, ["aaa\n\n", "bbb\n\nccc"])

        newline_chunks = telegram_report.split_html_chunks("aaa\nbbb ccc", 10)
        self.assertEqual(newline_chunks[0], "aaa\n")
        self.assert_valid_chunks("aaa\nbbb ccc", newline_chunks, 10, 10)

        space_chunks = telegram_report.split_html_chunks("alpha beta gamma", 12)
        self.assertEqual(space_chunks[0], "alpha beta ")
        self.assertEqual(space_chunks[1], "gamma")

        hard_chunks = telegram_report.split_html_chunks("abcdefghij", 4)
        self.assertEqual(hard_chunks, ["abcd", "efgh", "ij"])

    def test_split_respects_utf16_limits_for_emoji(self):
        original = "😀" * 7
        chunks = telegram_report.split_html_chunks(original, 5)
        self.assertEqual(chunks, ["😀😀", "😀😀", "😀😀", "😀"])
        for chunk in chunks:
            self.assertLessEqual(telegram_report.utf16_length(chunk), 5)
        self.assertEqual("".join(chunks), original)

        tagged = "<b>" + "😀" * 4 + "</b>"
        tagged_chunks = telegram_report.split_html_chunks(tagged, 11)
        self.assertEqual(tagged_chunks, ["<b>😀😀</b>", "<b>😀😀</b>"])
        self.assert_valid_chunks(tagged, tagged_chunks, 11, 11)

    def test_split_processes_long_word_inside_pre_and_code(self):
        original = "<pre><code>" + "x" * 50 + "</code></pre>"
        chunks = telegram_report.split_html_chunks(original, 30)
        self.assertGreater(len(chunks), 1)
        self.assert_valid_chunks(original, chunks, 30, 30)
        for chunk in chunks:
            self.assertTrue(chunk.startswith("<pre><code>"))
            self.assertTrue(chunk.endswith("</code></pre>"))

    def test_invalid_html_is_rejected_without_echoing_content(self):
        invalid = [
            "<script>alert(1)</script>",
            "<b>unclosed",
            "<b>mismatched</i>",
            "<b/>",
            "plain & unescaped",
            "1 < 2",
            "<!-- comment -->",
        ]
        for value in invalid:
            with self.subTest(value=value):
                with self.assertRaises(telegram_report.ConfigError) as caught:
                    telegram_report.split_html_chunks(value, 100)
                self.assertNotIn(value, str(caught.exception))


class PlanAndPolicyTests(TelegramReportTestBase):
    def test_silent_defaults_for_every_category(self):
        for category in (
            "trace",
            "status",
            "report",
            "question",
            "warning",
            "error",
            "security",
        ):
            with self.subTest(category=category):
                self.assertEqual(
                    telegram_report.default_silent(category),
                    category in {"trace", "status"},
                )

        defaults = {
            "trace.step": True,
            "status.plan": True,
            "report.result": False,
            "question.choice": False,
            "warning.soft": False,
            "error.run": False,
            "security.blocked": False,
        }
        for value, expected_silent in defaults.items():
            code, stdout, stderr = self.run_main(
                ["--dry-run", "--type", value, "hello"]
            )
            with self.subTest(value=value):
                self.assertEqual(code, 0, stderr)
                expected = (
                    "silent=true notify=false"
                    if expected_silent
                    else "silent=false notify=true"
                )
                self.assertIn(expected, stdout)

        code, stdout, stderr = self.run_main(
            ["--dry-run", "--type", "trace.ack", "--loud", "hello"]
        )
        self.assertEqual(code, 0, stderr)
        self.assertIn("silent=false notify=true", stdout)

        code, stdout, stderr = self.run_main(
            ["--dry-run", "--type", "report.result", "--silent", "hello"]
        )
        self.assertEqual(code, 0, stderr)
        self.assertIn("silent=true notify=false", stdout)

    def test_emoji_header_and_plain_escaping(self):
        cases = [
            ("trace", "P4", "🔍 <code>[TRACE · trace.step]</code> · P4"),
            ("status", "P2", "📊 <code>[STATUS · status.session]</code> · P2"),
            (
                "report.summary",
                "P1",
                "📄 <code>[REPORT · report.summary]</code> · P1",
            ),
            (
                "report.milestone",
                "P0",
                "🏁 <code>[REPORT · report.milestone]</code> · P0",
            ),
            (
                "question",
                "P2",
                "❓ <code>[QUESTION · question.choice]</code> · P2",
            ),
            (
                "warning",
                "P2",
                "⚠️ <code>[WARNING · warning.action]</code> · P2",
            ),
            ("error", "P2", "❌ <code>[ERROR · error.tool]</code> · P2"),
            (
                "security",
                "P0",
                "🔒 <code>[SECURITY · security.alert]</code> · P0",
            ),
        ]
        for type_value, priority, expected_header in cases:
            with self.subTest(type_value=type_value):
                header = telegram_report.build_header(
                    telegram_report.resolve_message_type(type_value), priority
                )
                self.assertEqual(header, expected_header)

        message_type = telegram_report.resolve_message_type("report.summary")
        header = telegram_report.build_header(message_type, "P1")
        plan = telegram_report.build_report_plan(
            'A & B <tag> "quoted"',
            message_type=message_type,
            priority="P1",
            silent=False,
            plain=True,
        )
        self.assertEqual(plan.header, header)
        self.assertEqual(
            plan.messages,
            (header + '\nA &amp; B &lt;tag&gt; "quoted"',),
        )

    def test_plan_short_report_is_one_message_and_long_report_splits(self):
        message_type = telegram_report.resolve_message_type("report.milestone")
        short_plan = telegram_report.build_report_plan(
            "<b>Done</b>",
            message_type=message_type,
            priority="P2",
            silent=False,
        )
        self.assertEqual(
            short_plan.messages,
            ("🏁 <code>[REPORT · report.milestone]</code> · P2\n<b>Done</b>",),
        )
        self.assertLessEqual(
            telegram_report.utf16_length(short_plan.messages[0]), 4000
        )

        body = "".join(
            f"Раздел {i}: <b><i>подробности 😀 отчёта</i></b> &amp; "
            f'<a href="https://example.com/?a=1&amp;b=2">ссылка</a>\n\n'
            for i in range(120)
        ).strip()
        long_plan = telegram_report.build_report_plan(
            body,
            message_type=message_type,
            priority="P1",
            silent=True,
        )
        self.assertGreater(len(long_plan.messages), 1)
        self.assertTrue(long_plan.messages[0].startswith(long_plan.header + "\n"))
        for index, chunk in enumerate(long_plan.messages):
            with self.subTest(chunk_index=index):
                self.assertTrue(chunk)
                self.assertLessEqual(
                    telegram_report.utf16_length(chunk), 4000
                )
                telegram_report.tokenize_html(chunk)
                if index > 0:
                    self.assertFalse(chunk.startswith(long_plan.header))
        self.assertEqual(
            strip_tags(long_plan.messages[0].split("\n", 1)[1])
            + "".join(strip_tags(chunk) for chunk in long_plan.messages[1:]),
            strip_tags(body),
        )

    def test_plan_works_from_foreign_cwd_without_asset_files(self):
        with tempfile.TemporaryDirectory() as other_cwd:
            original_cwd = os.getcwd()
            os.chdir(other_cwd)
            try:
                code, stdout, stderr = self.run_main(
                    [
                        "--dry-run",
                        "--type",
                        "report.milestone",
                        "--priority",
                        "P3",
                        "hello",
                    ]
                )
            finally:
                os.chdir(original_cwd)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        self.assertIn("type=report.milestone", stdout)
        self.assertIn("priority=P3", stdout)
        self.assertIn("messages=1", stdout)


class DryRunTests(TelegramReportTestBase):
    def test_dry_run_prints_complete_plan_without_network(self):
        code, stdout, stderr = self.run_main(
            [
                "--dry-run",
                "--type",
                "report.milestone",
                "--priority",
                "p1",
                "<b>Готово</b>",
            ]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stderr, "")
        lines = stdout.strip().splitlines()
        self.assertEqual(len(lines), 2)
        self.assertEqual(
            lines[0],
            "dry run: type=report.milestone priority=P1 "
            "silent=false notify=true messages=1",
        )
        self.assertTrue(lines[1].startswith("dry run chunks (UTF-16 units): "))
        length = int(lines[1].split(": ", 1)[1])
        expected = (
            "🏁 <code>[REPORT · report.milestone]</code> · P1\n<b>Готово</b>"
        )
        self.assertEqual(length, telegram_report.utf16_length(expected))
        self.assertNotIn("card", stdout)
        self.assertNotIn("file=", stdout)
        self.assertNotIn(FAKE_TOKEN, stdout + stderr)
        self.assertNotIn(str(FAKE_CHAT_ID), stdout + stderr)

    def test_dry_run_supports_stdin_and_plain_escaping(self):
        body = "A & B <tag>"
        code, stdout, stderr = self.run_main(
            ["--dry-run", "--plain", "--type", "warning.retry"], stdin=body
        )
        self.assertEqual(code, 0, stderr)
        lines = stdout.strip().splitlines()
        self.assertIn("type=warning.retry", lines[0])
        self.assertIn("priority=P2", lines[0])
        self.assertIn("silent=false notify=true", lines[0])
        length = int(lines[1].split(": ", 1)[1])
        escaped = "A &amp; B &lt;tag&gt;"
        header = "⚠️ <code>[WARNING · warning.retry]</code> · P2"
        self.assertEqual(length, telegram_report.utf16_length(header + "\n" + escaped))

    def test_dry_run_validates_config(self):
        missing_token = Path(self.tempdir.name) / "missing-token"
        with mock.patch.dict(
            os.environ, {"GHOSTLINK_TELEGRAM_TOKEN_FILE": str(missing_token)}
        ):
            code, stdout, stderr = self.run_main(["--dry-run", "hello"])
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("token file not found", stderr)
        self.assertNotIn(FAKE_TOKEN, stdout + stderr)

    def test_dry_run_rejects_invalid_html_without_echoing_content(self):
        code, stdout, stderr = self.run_main(
            ["--dry-run", "--type", "report.result", "<b>unclosed"]
        )
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("invalid HTML input", stderr)
        self.assertNotIn("<b>unclosed", stderr)


class DeliveryTests(TelegramReportTestBase):
    def setUp(self):
        super().setUp()
        self.server = self.start_server()
        self.env_patch.stop()
        self.env_patch = mock.patch.dict(
            os.environ,
            {
                "GHOSTLINK_TELEGRAM_TOKEN_FILE": str(self.token_file),
                "GHOSTLINK_REPORT_CHAT_ID": str(FAKE_CHAT_ID),
                "GHOSTLINK_TELEGRAM_API_BASE": self.server.base_url,
            },
            clear=False,
        )
        self.env_patch.start()
        self.addCleanup(self.env_patch.stop)

    def assert_send_message_request(self, request, *, silent):
        self.assertEqual(request.method, "POST")
        self.assertEqual(request.path, f"/bot{FAKE_TOKEN}/sendMessage")
        self.assertEqual(request.headers["Content-Type"], "application/json")
        payload = json.loads(request.body.decode("utf-8"))
        self.assertEqual(
            set(payload),
            {
                "chat_id",
                "text",
                "parse_mode",
                "disable_notification",
                "disable_web_page_preview",
            },
        )
        self.assertEqual(payload["chat_id"], FAKE_CHAT_ID)
        self.assertEqual(payload["parse_mode"], "HTML")
        self.assertIs(payload["disable_notification"], silent)
        self.assertIs(payload["disable_web_page_preview"], True)
        self.assertEqual(telegram_report.utf16_length(payload["text"]) <= 4000, True)
        telegram_report.tokenize_html(payload["text"])
        return payload["text"]

    def test_short_report_sends_single_html_message(self):
        body = "<b>Готово</b> &amp; проверено"
        code, stdout, stderr = self.run_main(
            [
                "--type",
                "report.milestone",
                "--priority",
                "p0",
                body,
            ]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stdout, "sent 1 message(s)\n")
        self.assertEqual(stderr, "")
        self.assertEqual(len(self.server.requests), 1)
        text = self.assert_send_message_request(
            self.server.requests[0], silent=False
        )
        self.assertEqual(
            text,
            "🏁 <code>[REPORT · report.milestone]</code> · P0\n" + body,
        )

    def test_silent_default_and_overrides_in_delivery(self):
        code, stdout, stderr = self.run_main(
            ["--type", "trace.ack", "trace message"]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stdout, "sent 1 message(s)\n")
        text = self.assert_send_message_request(
            self.server.requests[0], silent=True
        )
        self.assertTrue(
            text.startswith("🔍 <code>[TRACE · trace.ack]</code> · P2\ntrace message")
        )

        self.server.requests.clear()
        code, stdout, stderr = self.run_main(
            ["--type", "trace.ack", "--loud", "loud trace"]
        )
        self.assertEqual(code, 0, stderr)
        self.assert_send_message_request(self.server.requests[0], silent=False)

        self.server.requests.clear()
        code, stdout, stderr = self.run_main(
            ["--type", "report.result", "--silent", "silent report"]
        )
        self.assertEqual(code, 0, stderr)
        self.assert_send_message_request(self.server.requests[0], silent=True)

    def test_long_report_sends_sequential_send_message_chunks(self):
        blocks = []
        for index in range(12):
            blocks.append(
                f"<b><i>Раздел {index}</i></b>: "
                + ("подробность 😀 отчёта со <strong>ссылкой</strong> " * 14)
                + '\n<a href="https://example.com/?a=1&amp;b=2">ссылка</a>\n\n'
            )
        body = "".join(blocks)
        code, stdout, stderr = self.run_main(
            ["--type", "report.result", "--priority", "P1", body]
        )
        self.assertEqual(code, 0, stderr)
        requests = self.server.requests
        self.assertGreaterEqual(len(requests), 3)
        self.assertEqual(stdout, f"sent {len(requests)} message(s)\n")

        header = "📄 <code>[REPORT · report.result]</code> · P1"
        texts = []
        for index, request in enumerate(requests):
            with self.subTest(request_index=index):
                text = self.assert_send_message_request(request, silent=False)
                self.assertTrue(text)
                if index == 0:
                    self.assertTrue(text.startswith(header + "\n"))
                else:
                    self.assertFalse(text.startswith(header))
                texts.append(text)

        visible = strip_tags(texts[0].split("\n", 1)[1]) + "".join(
            strip_tags(text) for text in texts[1:]
        )
        self.assertEqual(visible, strip_tags(body.strip()))

    def test_delivery_works_from_foreign_cwd_without_asset_files(self):
        with tempfile.TemporaryDirectory() as other_cwd:
            original_cwd = os.getcwd()
            os.chdir(other_cwd)
            try:
                code, stdout, stderr = self.run_main(
                    ["--type", "status.service", "status update"]
                )
            finally:
                os.chdir(original_cwd)
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stdout, "sent 1 message(s)\n")
        self.assertEqual(len(self.server.requests), 1)
        text = self.assert_send_message_request(
            self.server.requests[0], silent=True
        )
        self.assertEqual(
            text,
            "📊 <code>[STATUS · status.service]</code> · P2\nstatus update",
        )

    def test_http_failure_is_sanitized_and_stops_continuations(self):
        self.server.status = 401
        self.server.response_body = json.dumps(
            {
                "ok": False,
                "description": f"SECRET_RESPONSE_BODY token={FAKE_TOKEN} chat={FAKE_CHAT_ID}",
            }
        ).encode("utf-8")
        body = "".join(
            f"<b>Раздел {i}</b>\n" + ("текст " * 400) + "\n\n" for i in range(4)
        )
        code, stdout, stderr = self.run_main(["--type", "report.result", body])
        self.assertEqual(code, 1)
        self.assertEqual(stdout, "")
        self.assertEqual(stderr, "telegram http error: 401\n")
        self.assertEqual(len(self.server.requests), 1)
        combined = stdout + stderr
        for forbidden in (
            FAKE_TOKEN,
            str(FAKE_CHAT_ID),
            "SECRET_RESPONSE_BODY",
            "http://",
            "/bot",
        ):
            self.assertNotIn(forbidden, combined)

    def test_response_not_ok_error_is_sanitized(self):
        self.server.response_body = json.dumps(
            {
                "ok": False,
                "description": f"SECRET_RESPONSE_BODY token={FAKE_TOKEN} chat={FAKE_CHAT_ID}",
            }
        ).encode("utf-8")
        code, stdout, stderr = self.run_main(
            ["--type", "report.result", "hello"]
        )
        self.assertEqual(code, 1)
        self.assertEqual(stdout, "")
        self.assertEqual(stderr, "telegram response error: not ok\n")
        combined = stdout + stderr
        for forbidden in (
            FAKE_TOKEN,
            str(FAKE_CHAT_ID),
            "SECRET_RESPONSE_BODY",
            "http://",
            "/bot",
        ):
            self.assertNotIn(forbidden, combined)

    def test_invalid_json_response_is_sanitized(self):
        self.server.response_body = (
            f"NOT_JSON SECRET_RESPONSE_BODY token={FAKE_TOKEN} chat={FAKE_CHAT_ID}"
        ).encode("utf-8")
        code, stdout, stderr = self.run_main(
            ["--type", "report.result", "hello"]
        )
        self.assertEqual(code, 1)
        self.assertEqual(stdout, "")
        self.assertEqual(stderr, "telegram response error: invalid JSON\n")
        combined = stdout + stderr
        for forbidden in (
            FAKE_TOKEN,
            str(FAKE_CHAT_ID),
            "SECRET_RESPONSE_BODY",
            "NOT_JSON",
            "http://",
            "/bot",
        ):
            self.assertNotIn(forbidden, combined)

    def test_network_failure_is_sanitized(self):
        closed_base = f"http://127.0.0.1:{unused_port()}"
        with mock.patch.dict(
            os.environ, {"GHOSTLINK_TELEGRAM_API_BASE": closed_base}
        ):
            code, stdout, stderr = self.run_main(
                ["--type", "report.result", "hello"]
            )
        self.assertEqual(code, 1)
        self.assertEqual(stdout, "")
        self.assertTrue(stderr.startswith("network error: "), stderr)
        combined = stdout + stderr
        for forbidden in (
            FAKE_TOKEN,
            str(FAKE_CHAT_ID),
            "http://",
            "/bot",
            "127.0.0.1",
        ):
            self.assertNotIn(forbidden, combined)


if __name__ == "__main__":
    unittest.main()
