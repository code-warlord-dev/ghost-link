"""Stdlib tests for scripts/telegram-report.py using a loopback mock Bot API."""

import contextlib
import http.server
import importlib.util
import io
import json
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
SCRIPT_PATH = ROOT / "scripts" / "telegram-report.py"
BANNER_DIR = ROOT / "assets" / "banners"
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


def parse_multipart(content_type, body):
    boundary = content_type.split("boundary=", 1)[1].strip().strip('"')
    delimiter = b"--" + boundary.encode("ascii")
    raw_parts = body.split(delimiter)
    assert raw_parts[0] == b"", "multipart body must start with boundary"
    fields = {}
    for raw in raw_parts[1:]:
        if raw.startswith(b"--"):
            continue
        if raw.startswith(b"\r\n"):
            raw = raw[2:]
        if raw.endswith(b"\r\n"):
            raw = raw[:-2]
        header_blob, data = raw.split(b"\r\n\r\n", 1)
        headers = header_blob.decode("utf-8").split("\r\n")
        disposition = headers[0]
        name = disposition.split('name="', 1)[1].split('"', 1)[0]
        filename = None
        if 'filename="' in disposition:
            filename = disposition.split('filename="', 1)[1].split('"', 1)[0]
        part_content_type = None
        for header in headers[1:]:
            if header.lower().startswith("content-type:"):
                part_content_type = header.split(":", 1)[1].strip()
        fields[name] = {
            "data": data,
            "filename": filename,
            "content_type": part_content_type,
        }
    return fields


def strip_tags(html_text):
    atoms = telegram_report.tokenize_html(html_text)
    return "".join(atom.raw for atom in atoms if atom.kind not in {"open", "close"})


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
                "GHOSTLINK_TELEGRAM_API_BASE": "http://127.0.0.1:9",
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
    def test_all_subtypes_map_to_cards(self):
        expected = {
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
        for subtype, card in expected.items():
            with self.subTest(subtype=subtype):
                resolved = telegram_report.resolve_message_type(subtype)
                self.assertEqual(resolved.subtype, subtype)
                self.assertEqual(resolved.category, subtype.split(".", 1)[0])
                self.assertEqual(resolved.card, card)
                self.assertEqual(resolved.banner_filename, f"{card}.webp")
                self.assertTrue((BANNER_DIR / resolved.banner_filename).is_file())

    def test_bare_categories_use_documented_defaults(self):
        expected = {
            "trace": ("trace.step", "trace.step"),
            "status": ("status.session", "status.session"),
            "report": ("report.summary", "report.result"),
            "question": ("question.choice", "question.choice"),
            "warning": ("warning.action", "warning.action"),
            "error": ("error.tool", "error.tool"),
            "security": ("security.alert", "security.alert"),
        }
        for category, (subtype, card) in expected.items():
            with self.subTest(category=category):
                resolved = telegram_report.resolve_message_type(category)
                self.assertEqual(resolved.category, category)
                self.assertEqual(resolved.subtype, subtype)
                self.assertEqual(resolved.card, card)
                self.assertTrue((BANNER_DIR / resolved.banner_filename).is_file())

    def test_type_and_priority_are_case_insensitive_and_defaulted(self):
        resolved = telegram_report.resolve_message_type("  RePoRt.MiLeStOnE ")
        self.assertEqual(resolved.subtype, "report.milestone")
        self.assertEqual(resolved.card, "report.milestone")
        self.assertEqual(telegram_report.normalize_priority("p1"), "P1")
        parsed = telegram_report.build_parser().parse_args(["--plain", "hello"])
        self.assertEqual(parsed.type, "report.summary")
        self.assertEqual(parsed.priority, "P2")
        self.assertFalse(parsed.silent)
        self.assertFalse(parsed.loud)
        self.assertFalse(parsed.no_banner)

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

    def test_priority_header_and_plain_escaping(self):
        message_type = telegram_report.resolve_message_type("report.summary")
        header = telegram_report.build_header(message_type, "P1")
        self.assertEqual(header, "<code>[REPORT · report.summary]</code> · P1")

        plan = telegram_report.build_report_plan(
            'A & B <tag> "quoted"',
            message_type=message_type,
            priority="P1",
            silent=False,
            plain=True,
        )
        self.assertEqual(plan.header, header)
        self.assertEqual(
            plan.messages[0],
            header + '\nA &amp; B &lt;tag&gt; "quoted"',
        )
        self.assertTrue(plan.messages[0].startswith(header + "\n"))

        trace_header = telegram_report.build_header(
            telegram_report.resolve_message_type("trace"), "P4"
        )
        self.assertEqual(trace_header, "<code>[TRACE · trace.step]</code> · P4")
        security_header = telegram_report.build_header(
            telegram_report.resolve_message_type("security"), "P0"
        )
        self.assertEqual(
            security_header, "<code>[SECURITY · security.alert]</code> · P0"
        )

    def test_plan_fits_short_body_in_caption_and_splits_long_body(self):
        short_type = telegram_report.resolve_message_type("report.milestone")
        short_plan = telegram_report.build_report_plan(
            "<b>Done</b>",
            message_type=short_type,
            priority="P2",
            silent=False,
        )
        self.assertEqual(len(short_plan.messages), 1)
        self.assertEqual(short_plan.banner_filename, "report.milestone.webp")
        self.assertLessEqual(telegram_report.utf16_length(short_plan.messages[0]), 1000)

        body = "".join(f"Раздел {i}: <i>подробности отчёта</i>\n\n" for i in range(120))
        long_plan = telegram_report.build_report_plan(
            body,
            message_type=short_type,
            priority="P1",
            silent=True,
        )
        self.assertGreater(len(long_plan.messages), 1)
        self.assertLessEqual(telegram_report.utf16_length(long_plan.messages[0]), 1000)
        self.assertTrue(long_plan.messages[0].startswith(long_plan.header + "\n"))
        for chunk in long_plan.messages[1:]:
            self.assertGreater(len(chunk), 0)
            self.assertNotIn(long_plan.header, chunk)
            self.assertLessEqual(telegram_report.utf16_length(chunk), 4000)
        for chunk in long_plan.messages:
            telegram_report.tokenize_html(chunk)

        no_banner_plan = telegram_report.build_report_plan(
            body,
            message_type=short_type,
            priority="P2",
            silent=False,
            no_banner=True,
        )
        self.assertIsNone(no_banner_plan.banner_filename)
        self.assertGreater(len(no_banner_plan.messages), 1)
        self.assertLessEqual(
            telegram_report.utf16_length(no_banner_plan.messages[0]), 4000
        )
        for chunk in no_banner_plan.messages[1:]:
            self.assertLessEqual(telegram_report.utf16_length(chunk), 4000)

    def test_missing_banner_fails_safely_and_assets_ignore_cwd(self):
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
        self.assertIn("banner=report.milestone.webp", stdout)

        missing = Path(self.tempdir.name) / "missing-banners"
        with mock.patch.object(telegram_report, "BANNER_DIR", missing):
            code, stdout, stderr = self.run_main(
                ["--dry-run", "--type", "report.result", "hello"]
            )
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("banner asset not found: report.result.webp", stderr)
        self.assertNotIn(FAKE_TOKEN, stderr)
        self.assertNotIn(str(FAKE_CHAT_ID), stderr)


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
        self.assertIn("type=report.milestone", lines[0])
        self.assertIn("card=report.milestone", lines[0])
        self.assertIn("banner=report.milestone.webp", lines[0])
        self.assertIn("priority=P1", lines[0])
        self.assertIn("silent=false notify=true", lines[0])
        self.assertIn("messages=1", lines[0])
        self.assertTrue(lines[1].startswith("dry run chunks (UTF-16 units): "))
        length = int(lines[1].split(": ", 1)[1])
        expected = (
            "<code>[REPORT · report.milestone]</code> · P1\n<b>Готово</b>"
        )
        self.assertEqual(length, telegram_report.utf16_length(expected))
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
        self.assertIn("card=warning.soft", lines[0])
        self.assertIn("banner=warning.soft.webp", lines[0])
        self.assertIn("priority=P2", lines[0])
        self.assertIn("silent=false notify=true", lines[0])
        length = int(lines[1].split(": ", 1)[1])
        escaped = "A &amp; B &lt;tag&gt;"
        header = "<code>[WARNING · warning.retry]</code> · P2"
        self.assertEqual(length, telegram_report.utf16_length(header + "\n" + escaped))

    def test_dry_run_no_banner_skips_banner_asset_check(self):
        missing = Path(self.tempdir.name) / "missing-banners"
        with mock.patch.object(telegram_report, "BANNER_DIR", missing):
            code, stdout, stderr = self.run_main(
                ["--dry-run", "--no-banner", "--type", "report.result", "hello"]
            )
        self.assertEqual(code, 0, stderr)
        self.assertIn("card=report.result", stdout)
        self.assertIn("banner=none", stdout)
        self.assertIn("messages=1", stdout)

    def test_dry_run_validates_config(self):
        missing_token = Path(self.tempdir.name) / "missing-token"
        with mock.patch.dict(
            os.environ, {"GHOSTLINK_TELEGRAM_TOKEN_FILE": str(missing_token)}
        ):
            code, stdout, stderr = self.run_main(["--dry-run", "hello"])
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("token file not found", stderr)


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

    def test_short_report_sends_only_photo_caption_multipart(self):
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
        request = self.server.requests[0]
        self.assertEqual(request.method, "POST")
        self.assertEqual(request.path, f"/bot{FAKE_TOKEN}/sendPhoto")
        content_type = request.headers["Content-Type"]
        self.assertTrue(content_type.startswith("multipart/form-data; boundary="))
        fields = parse_multipart(content_type, request.body)
        self.assertEqual(
            set(fields),
            {"chat_id", "caption", "parse_mode", "disable_notification", "photo"},
        )
        self.assertEqual(fields["chat_id"]["data"], str(FAKE_CHAT_ID).encode())
        self.assertEqual(fields["parse_mode"]["data"], b"HTML")
        self.assertEqual(fields["disable_notification"]["data"], b"false")
        header = "<code>[REPORT · report.milestone]</code> · P0"
        self.assertEqual(
            fields["caption"]["data"].decode("utf-8"), header + "\n" + body
        )
        self.assertEqual(fields["photo"]["filename"], "report.milestone.webp")
        self.assertEqual(fields["photo"]["content_type"], "image/webp")
        self.assertEqual(
            fields["photo"]["data"],
            (BANNER_DIR / "report.milestone.webp").read_bytes(),
        )

    def test_silent_default_and_loud_override_in_delivery(self):
        code, stdout, stderr = self.run_main(
            ["--type", "trace.ack", "trace message"]
        )
        self.assertEqual(code, 0, stderr)
        self.assertEqual(stdout, "sent 1 message(s)\n")
        fields = parse_multipart(
            self.server.requests[0].headers["Content-Type"],
            self.server.requests[0].body,
        )
        self.assertEqual(fields["disable_notification"]["data"], b"true")
        self.assertEqual(fields["photo"]["filename"], "trace.step.webp")
        self.assertEqual(
            fields["caption"]["data"].decode("utf-8"),
            "<code>[TRACE · trace.ack]</code> · P2\ntrace message",
        )

        self.server.requests.clear()
        code, stdout, stderr = self.run_main(
            ["--type", "trace.ack", "--loud", "loud trace"]
        )
        self.assertEqual(code, 0, stderr)
        fields = parse_multipart(
            self.server.requests[0].headers["Content-Type"],
            self.server.requests[0].body,
        )
        self.assertEqual(fields["disable_notification"]["data"], b"false")

        self.server.requests.clear()
        code, stdout, stderr = self.run_main(
            ["--type", "report.result", "--silent", "silent report"]
        )
        self.assertEqual(code, 0, stderr)
        fields = parse_multipart(
            self.server.requests[0].headers["Content-Type"],
            self.server.requests[0].body,
        )
        self.assertEqual(fields["disable_notification"]["data"], b"true")

    def test_long_report_sends_photo_caption_then_message_chunks(self):
        blocks = []
        for index in range(12):
            blocks.append(
                f"<i>Раздел {index}</i>: "
                + ("подробность отчёта со <b>ссылкой</b> " * 14)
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

        first = requests[0]
        self.assertEqual(first.path, f"/bot{FAKE_TOKEN}/sendPhoto")
        fields = parse_multipart(
            first.headers["Content-Type"], first.body
        )
        caption = fields["caption"]["data"].decode("utf-8")
        header = "<code>[REPORT · report.result]</code> · P1"
        self.assertTrue(caption.startswith(header + "\n"))
        self.assertLessEqual(telegram_report.utf16_length(caption), 1000)
        telegram_report.tokenize_html(caption)
        self.assertEqual(fields["photo"]["filename"], "report.result.webp")
        self.assertEqual(fields["disable_notification"]["data"], b"false")

        continuation_texts = []
        for request in requests[1:]:
            self.assertEqual(request.path, f"/bot{FAKE_TOKEN}/sendMessage")
            payload = json.loads(request.body.decode("utf-8"))
            self.assertEqual(payload["chat_id"], FAKE_CHAT_ID)
            self.assertEqual(payload["parse_mode"], "HTML")
            self.assertIs(payload["disable_notification"], False)
            self.assertIs(payload["disable_web_page_preview"], True)
            text = payload["text"]
            self.assertTrue(text)
            self.assertFalse(text.startswith(header))
            self.assertLessEqual(telegram_report.utf16_length(text), 4000)
            telegram_report.tokenize_html(text)
            continuation_texts.append(text)

        caption_body = caption.split("\n", 1)[1]
        visible = strip_tags(caption_body) + "".join(
            strip_tags(text) for text in continuation_texts
        )
        self.assertEqual(visible, strip_tags(body.strip()))

    def test_no_banner_sends_html_messages_only_without_assets(self):
        body = "".join(f"<b>Строка {i}</b>: " + ("данные " * 40) + "\n\n" for i in range(14))
        missing = Path(self.tempdir.name) / "missing-banners"
        with mock.patch.object(telegram_report, "BANNER_DIR", missing):
            code, stdout, stderr = self.run_main(
                ["--no-banner", "--type", "status.plan", body]
            )
        self.assertEqual(code, 0, stderr)
        requests = self.server.requests
        self.assertGreaterEqual(len(requests), 2)
        self.assertEqual(stdout, f"sent {len(requests)} message(s)\n")
        header = "<code>[STATUS · status.plan]</code> · P2"
        texts = []
        for index, request in enumerate(requests):
            self.assertEqual(request.path, f"/bot{FAKE_TOKEN}/sendMessage")
            payload = json.loads(request.body.decode("utf-8"))
            self.assertEqual(payload["chat_id"], FAKE_CHAT_ID)
            self.assertEqual(payload["parse_mode"], "HTML")
            self.assertIs(payload["disable_notification"], True)
            self.assertIs(payload["disable_web_page_preview"], True)
            text = payload["text"]
            self.assertTrue(text)
            self.assertLessEqual(telegram_report.utf16_length(text), 4000)
            telegram_report.tokenize_html(text)
            if index == 0:
                self.assertTrue(text.startswith(header + "\n"))
            else:
                self.assertFalse(text.startswith(header))
            texts.append(text)
        visible = strip_tags(texts[0].split("\n", 1)[1]) + "".join(
            strip_tags(text) for text in texts[1:]
        )
        self.assertEqual(visible, strip_tags(body.strip()))

    def test_photo_failure_is_sanitized_and_stops_continuations(self):
        self.server.status = 401
        self.server.response_body = json.dumps(
            {
                "ok": False,
                "description": f"SECRET_RESPONSE_BODY token={FAKE_TOKEN} chat={FAKE_CHAT_ID}",
            }
        ).encode("utf-8")
        body = "".join(f"<b>Раздел {i}</b>\n" + ("текст " * 400) + "\n\n" for i in range(4))
        code, stdout, stderr = self.run_main(
            ["--type", "report.result", body]
        )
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
            "sendPhoto",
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
            ["--no-banner", "--type", "report.result", "hello"]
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
            ["--no-banner", "--type", "report.result", "hello"]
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


if __name__ == "__main__":
    unittest.main()
