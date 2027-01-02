"""Stdlib tests for the scripts/check-markdown.sh lint wrapper."""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT_PATH = ROOT / "scripts" / "check-markdown.sh"


class CheckMarkdownTests(unittest.TestCase):
    def setUp(self):
        self.tempdir = tempfile.TemporaryDirectory()
        self.addCleanup(self.tempdir.cleanup)
        self.temp = Path(self.tempdir.name)

        self.repo_root = self.temp / "repo"
        scripts_dir = self.repo_root / "scripts"
        scripts_dir.mkdir(parents=True)
        self.script = scripts_dir / "check-markdown.sh"
        shutil.copy2(SCRIPT_PATH, self.script)

        self.bin_dir = self.temp / "bin"
        self.bin_dir.mkdir()
        self._symlink_host_tool("bash")
        self._symlink_host_tool("dirname")

        self.args_file = self.temp / "args.bin"
        self.cwd_file = self.temp / "cwd.txt"
        self.calls_file = self.temp / "calls.txt"
        self.foreign_cwd = self.temp / "elsewhere"
        self.foreign_cwd.mkdir()

    def _symlink_host_tool(self, name):
        target = shutil.which(name)
        self.assertIsNotNone(target, f"required host tool not found: {name}")
        os.symlink(target, self.bin_dir / name)

    def add_fake_tool(self, name, *, exit_code=0):
        path = self.bin_dir / name
        path.write_text(
            "#!/bin/sh\n"
            'if [ "$#" -gt 0 ]; then\n'
            '  printf "%s\\0" "$@" > "$FAKE_ARGS_FILE"\n'
            "else\n"
            '  : > "$FAKE_ARGS_FILE"\n'
            "fi\n"
            'pwd > "$FAKE_CWD_FILE"\n'
            'printf "%s\\n" "$0" >> "$FAKE_CALLS_FILE"\n'
            f"exit {exit_code}\n",
            encoding="utf-8",
        )
        path.chmod(0o755)

    def run_script(self, args):
        env = {
            "PATH": str(self.bin_dir),
            "FAKE_ARGS_FILE": str(self.args_file),
            "FAKE_CWD_FILE": str(self.cwd_file),
            "FAKE_CALLS_FILE": str(self.calls_file),
        }
        return subprocess.run(
            [str(self.script), *args],
            cwd=self.foreign_cwd,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    def recorded_args(self):
        raw = self.args_file.read_bytes()
        if not raw:
            return []
        self.assertTrue(raw.endswith(b"\0"))
        return [part.decode("utf-8") for part in raw[:-1].split(b"\0")]

    def recorded_calls(self):
        if not self.calls_file.exists():
            return []
        return self.calls_file.read_text(encoding="utf-8").splitlines()

    def assert_ran_from_repo_root(self):
        recorded_cwd = Path(self.cwd_file.read_text(encoding="utf-8").strip())
        self.assertEqual(recorded_cwd.resolve(), self.repo_root.resolve())

    def test_deno_is_preferred_and_arguments_are_forwarded(self):
        self.add_fake_tool("deno")
        self.add_fake_tool("npx")

        result = self.run_script(["--fix", "docs/check list.md", "README.md"])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.recorded_calls(), [str(self.bin_dir / "deno")])
        self.assertEqual(
            self.recorded_args(),
            [
                "run",
                "-A",
                "npm:markdownlint-cli2@0.25.0",
                "--fix",
                "docs/check list.md",
                "README.md",
            ],
        )
        self.assert_ran_from_repo_root()

    def test_npx_fallback_when_deno_is_missing(self):
        self.add_fake_tool("npx")

        result = self.run_script(["--config", ".markdownlint-cli2.yaml"])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.recorded_calls(), [str(self.bin_dir / "npx")])
        self.assertEqual(
            self.recorded_args(),
            [
                "--yes",
                "markdownlint-cli2@0.25.0",
                "--config",
                ".markdownlint-cli2.yaml",
            ],
        )
        self.assert_ran_from_repo_root()

    def test_missing_deno_and_npx_exits_2_with_static_error(self):
        result = self.run_script(["README.md"])

        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertEqual(
            result.stderr,
            "check-markdown: markdownlint-cli2@0.25.0 requires Deno or Node.js/npx\n",
        )
        self.assertEqual(self.recorded_calls(), [])
        self.assertFalse(self.args_file.exists())

    def test_deno_nonzero_exit_is_propagated_without_npx_fallback(self):
        self.add_fake_tool("deno", exit_code=7)
        self.add_fake_tool("npx")

        result = self.run_script([])

        self.assertEqual(result.returncode, 7)
        self.assertEqual(self.recorded_calls(), [str(self.bin_dir / "deno")])

    def test_npx_nonzero_exit_is_propagated(self):
        self.add_fake_tool("npx", exit_code=3)

        result = self.run_script([])

        self.assertEqual(result.returncode, 3)
        self.assertEqual(self.recorded_calls(), [str(self.bin_dir / "npx")])


if __name__ == "__main__":
    unittest.main()
