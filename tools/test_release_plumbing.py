#!/usr/bin/env python3
"""Self-test for the B7 release plumbing (`tools/release.py`, `tools/check_versions.py`).

Runs the manifest generator against fake artifacts + signatures, then proves the publish gate
refuses an unsigned stable release and allows a nightly. Cross-platform, standard library only, no
network — it is the CI step that keeps the release scripts honest without a release.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
FAILURES: list[str] = []


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, *args],
        cwd=REPO_ROOT,
        text=True,
        capture_output=True,
        check=False,
    )


def expect(condition: bool, message: str) -> None:
    if not condition:
        FAILURES.append(message)


def main() -> int:
    with tempfile.TemporaryDirectory() as temporary:
        work = Path(temporary)
        windows = work / "codedon_0.0.0_x64-setup.exe"
        app = work / "codedon.app.tar.gz"
        windows.write_bytes(b"installer-bytes")
        app.write_bytes(b"app-archive-bytes")
        windows_sig = work / "win.sig"
        app_sig = work / "app.sig"
        signature = (
            "untrusted comment: signature from minisign secret key\nAAAA\n"
            "trusted comment: timestamp:1764712800\tfile:codedon\tversion:0.0.0\nBBBB\n"
        )
        windows_sig.write_text(signature, encoding="utf-8")
        app_sig.write_text(signature, encoding="utf-8")

        manifest_path = work / "latest.json"
        result = run(
            "tools/release.py",
            "manifest",
            "--version",
            "0.0.0",
            "--pub-date",
            "2026-12-02T00:00:00Z",
            "--base-url",
            "https://example.invalid/download/v0.0.0",
            "--windows-exe",
            str(windows),
            "--windows-sig",
            str(windows_sig),
            "--app-tar",
            str(app),
            "--app-sig",
            str(app_sig),
            "--windows-publisher",
            "codedon contributors",
            "--macos-team-id",
            "TEAMID",
            "--out",
            str(manifest_path),
        )
        expect(result.returncode == 0, f"manifest generation failed: {result.stderr}")
        if manifest_path.is_file():
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            expect(manifest.get("version") == "0.0.0", "manifest version is wrong")
            expect(manifest.get("channel") == "stable", "manifest channel is wrong")
            keys = set(manifest.get("platforms", {}))
            for key in (
                "windows-x86_64-nsis",
                "windows-x86_64",
                "darwin-aarch64-app",
                "darwin-aarch64",
                "darwin-x86_64-app",
                "darwin-x86_64",
            ):
                expect(key in keys, f"manifest is missing the {key} platform key")
            # The signature field must be base64 of the .sig text, not the raw text.
            signature_field = manifest["platforms"]["windows-x86_64-nsis"]["signature"]
            expect(
                not signature_field.startswith("untrusted comment"),
                "the manifest signature field is not base64-encoded",
            )

        claims_path = work / "claims.json"
        result = run(
            "tools/release.py",
            "claims",
            "--version",
            "0.0.0",
            "--channel",
            "stable",
            "--artifacts",
            str(work),
            "--out",
            str(claims_path),
        )
        expect(result.returncode == 0, f"claims generation failed: {result.stderr}")
        result = run(
            "tools/release.py", "gate", "--claims", str(claims_path), "--channel", "stable"
        )
        expect(
            result.returncode != 0,
            "the publish gate accepted an unsigned stable release",
        )
        expect(
            "unsigned" in result.stderr,
            "the publish refusal does not name the missing signature",
        )
        result = run(
            "tools/release.py", "gate", "--claims", str(claims_path), "--channel", "nightly"
        )
        expect(
            result.returncode == 0,
            f"a nightly unsigned release should be publishable: {result.stderr}",
        )

    result = run("tools/check_versions.py", "--self-test")
    expect(result.returncode == 0, f"version self-test failed: {result.stderr}")
    result = run("tools/check_versions.py")
    expect(result.returncode == 0, f"the tree is not version-synced: {result.stderr}")

    if FAILURES:
        for failure in FAILURES:
            print(f"RELEASE PLUMBING FAILED: {failure}", file=sys.stderr)
        return 1
    print("release plumbing self-test: OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
