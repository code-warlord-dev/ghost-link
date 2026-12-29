#!/usr/bin/env python3
"""Validate tracked YAML and JSON files before they reach GitHub."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

try:
    import yaml
except ImportError:  # pragma: no cover - exercised only without PyYAML
    print(
        "check-config: PyYAML is required (python3 -m pip install pyyaml)",
        file=sys.stderr,
    )
    raise SystemExit(2)


def tracked_files() -> list[str]:
    output = subprocess.check_output(["git", "ls-files", "-z"])
    return [raw.decode("utf-8") for raw in output.split(b"\0") if raw]


def main() -> int:
    failures: list[str] = []
    yaml_count = 0
    json_count = 0

    for relative in tracked_files():
        path = Path(relative)
        if not path.is_file():
            continue

        suffix = path.suffix.lower()
        if suffix not in {".yml", ".yaml", ".json"}:
            continue
        try:
            text = path.read_text(encoding="utf-8")
            if suffix in {".yml", ".yaml"}:
                yaml.safe_load(text)
                yaml_count += 1
            elif suffix == ".json":
                json.loads(text)
                json_count += 1
        except (UnicodeDecodeError, json.JSONDecodeError, yaml.YAMLError) as error:
            failures.append(f"{relative}: {error}")

    if failures:
        print("Configuration syntax check failed:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1

    print(
        f"Configuration syntax OK: {yaml_count} YAML and {json_count} JSON files checked."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
