#!/usr/bin/env python3
"""The B7 release plumbing: the update manifest, the release claims ledger, and the publish gate.

Three subcommands, all standard-library only so the publish job needs no extra tooling:

    python tools/release.py manifest --version 0.1.0 --channel stable \
        --windows-exe bundle/nsis/codedon_0.1.0_x64-setup.exe \
        --windows-sig bundle/nsis/codedon_0.1.0_x64-setup.exe.sig \
        --app-tar bundle/macos/codedon.app.tar.gz \
        --app-sig bundle/macos/codedon.app.tar.gz.sig \
        --base-url https://github.com/codedon-dev/codedon/releases/download/v0.1.0 \
        --out latest.json

    python tools/release.py claims --version 0.1.0 --channel stable --artifacts dist \
        --windows-signed true --windows-publisher "codedon contributors" \
        --macos-team-id TEAMID --notarized true --out claims.json

    python tools/release.py gate --claims claims.json --channel stable

The manifest deliberately emits **both** the bundle-qualified updater keys
(`windows-x86_64-nsis`, `darwin-aarch64-app`) and the plain fallbacks (`windows-x86_64`,
`darwin-aarch64`), because the updater plugin only produces the bundle-qualified key when the
running binary carries the bundler's bundle-type marker; a rebuilt/copied binary may not.
`tools/check_versions.py` checks the version; this script checks the *artifact shape*.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import sys
from pathlib import Path

MANIFEST_SCHEMA_HINT = "https://github.com/codedon-dev/codedon/blob/main/docs/DISTRIBUTION.md"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_signature(path: Path) -> str:
    """The manifest's `signature` field: base64 of the `.sig` file text.

    The updater plugin decodes a base64 string to the minisign signature text before verifying
    (`tauri-plugin-updater` 2.14.1 `updater.rs:1893-1975`), which is exactly this encoding.
    """
    text = path.read_text(encoding="utf-8").strip()
    if not text:
        raise SystemExit(f"the signature file is empty: {path}")
    return base64.b64encode(text.encode("utf-8")).decode("ascii")


def artifact_entry(url: str, signature: str) -> dict[str, str]:
    return {"url": url, "signature": signature}


def command_manifest(args: argparse.Namespace) -> int:
    version = args.version
    base_url = args.base_url.rstrip("/")
    platforms: dict[str, dict[str, str]] = {}

    if args.windows_exe:
        exe = Path(args.windows_exe)
        if not exe.is_file():
            raise SystemExit(f"the Windows artifact does not exist: {exe}")
        if not args.windows_sig:
            raise SystemExit("--windows-sig is required when --windows-exe is given")
        signature = read_signature(Path(args.windows_sig))
        entry = artifact_entry(f"{base_url}/{exe.name}", signature)
        platforms["windows-x86_64-nsis"] = entry
        platforms["windows-x86_64"] = entry
    if args.app_tar:
        archive = Path(args.app_tar)
        if not archive.is_file():
            raise SystemExit(f"the macOS artifact does not exist: {archive}")
        if not args.app_sig:
            raise SystemExit("--app-sig is required when --app-tar is given")
        signature = read_signature(Path(args.app_sig))
        entry = artifact_entry(f"{base_url}/{archive.name}", signature)
        platforms["darwin-aarch64-app"] = entry
        platforms["darwin-aarch64"] = entry
        platforms["darwin-x86_64-app"] = entry
        platforms["darwin-x86_64"] = entry
    if not platforms:
        raise SystemExit("the manifest needs at least one platform artifact")

    manifest: dict[str, object] = {
        "version": version,
        "notes": args.notes or f"codedon {version}",
        "pub_date": args.pub_date,
        "channel": args.channel,
        "platforms": platforms,
    }
    if args.rollout is not None:
        manifest["rollout"] = args.rollout
    if args.min_supported:
        manifest["min_supported_version"] = args.min_supported
    platform_signature: dict[str, object] = {}
    if args.windows_publisher:
        platform_signature["windows"] = {"publisher": args.windows_publisher}
        if args.windows_thumbprint:
            platform_signature["windows"]["sha256"] = args.windows_thumbprint
    if args.macos_team_id:
        platform_signature["macos"] = {"team_id": args.macos_team_id}
        if args.notary_submission:
            platform_signature["macos"]["notary_submission"] = args.notary_submission
    if platform_signature:
        manifest["platform_signature"] = platform_signature

    # Integrity facts (minisign remains the authority; this is for the release audit and support).
    artifacts = [
        path for path in [args.windows_exe, args.app_tar] if path is not None
    ]
    if len(artifacts) == 1:
        manifest["artifact_sha256"] = sha256_file(Path(artifacts[0]))

    output = json.dumps(manifest, indent=2, sort_keys=False) + "\n"
    Path(args.out).write_text(output, encoding="utf-8")
    print(output)
    return 0


def command_claims(args: argparse.Namespace) -> int:
    artifacts_root = Path(args.artifacts) if args.artifacts else None
    artifacts: list[dict[str, object]] = []
    if artifacts_root and artifacts_root.is_dir():
        for path in sorted(artifacts_root.rglob("*")):
            if not path.is_file():
                continue
            if path.name == "claims.json" or path.name == "latest.json":
                continue
            artifacts.append(
                {
                    "path": str(path.relative_to(artifacts_root)).replace("\\", "/"),
                    "size": path.stat().st_size,
                    "sha256": sha256_file(path),
                }
            )
    sboms = []
    for candidate in args.sbom or []:
        path = Path(candidate)
        if path.is_file():
            sboms.append(
                {
                    "path": str(path),
                    "sha256": sha256_file(path),
                    "format": "CycloneDX",
                }
            )
    claims = {
        "schema": "release-claims/1",
        "version": args.version,
        "channel": args.channel,
        "signed": args.windows_signed == "true" or bool(args.macos_team_id),
        "windows": {
            "signed": args.windows_signed == "true",
            "publisher": args.windows_publisher,
            "signature": args.windows_signature,
        },
        "macos": {
            "signed": bool(args.macos_team_id),
            "team_id": args.macos_team_id,
            "notarized": args.notarized == "true",
            "notary_submission": args.notary_submission,
        },
        "updater": args.updater == "true",
        "artifacts": artifacts,
        "sboms": sboms,
        "notes": args.notes or [],
    }
    Path(args.out).write_text(json.dumps(claims, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"signed": claims["signed"], "artifacts": len(artifacts)}, indent=2))
    return 0


def command_gate(args: argparse.Namespace) -> int:
    claims_path = Path(args.claims)
    if not claims_path.is_file():
        print(f"PUBLISH REFUSED: no claims ledger at {claims_path}", file=sys.stderr)
        return 1
    claims = json.loads(claims_path.read_text(encoding="utf-8"))
    reasons: list[str] = []
    stable = args.channel == "stable"
    if not claims.get("signed", False):
        reasons.append(
            "the release is unsigned (no Authenticode signer and no Developer ID Team ID). "
            "The pipeline never fabricates a signature; only a nightly/dev channel may publish it."
        )
    if not claims.get("updater", False):
        reasons.append(
            "the release has no updater artifacts (the minisign key was absent), so clients "
            "could not update at all"
        )
    windows = claims.get("windows", {})
    macos = claims.get("macos", {})
    if not windows.get("signed", False):
        reasons.append("the Windows artifacts were not Authenticode-signed")
    if not macos.get("signed", False):
        reasons.append("the macOS app was not Developer-ID-signed")
    if not macos.get("notarized", False):
        reasons.append("the macOS app/DMG were not notarized and stapled")
    artifacts = claims.get("artifacts", [])
    if not artifacts:
        reasons.append("no artifacts are recorded in the claims ledger")
    if not claims.get("sboms"):
        reasons.append("no SBOM is recorded in the claims ledger")
    if reasons:
        print("PUBLISH REFUSED:" if stable else "PUBLISH WARNINGS:", file=sys.stderr)
        for reason in reasons:
            print(f"  - {reason}", file=sys.stderr)
        # A nightly/dev channel may publish unsigned, but still prints the reasons.
        return 1 if stable else 0
    print(f"PUBLISH ALLOWED: {len(artifacts)} artifact(s), signed and notarized")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="codedon release plumbing")
    sub = parser.add_subparsers(dest="command", required=True)

    manifest = sub.add_parser("manifest", help="generate the static update manifest")
    manifest.add_argument("--version", required=True)
    manifest.add_argument("--channel", default="stable", choices=["stable", "nightly", "dev"])
    manifest.add_argument("--notes")
    manifest.add_argument("--pub-date", required=True)
    manifest.add_argument("--rollout", type=int)
    manifest.add_argument("--min-supported")
    manifest.add_argument("--base-url", required=True)
    manifest.add_argument("--windows-exe")
    manifest.add_argument("--windows-sig")
    manifest.add_argument("--app-tar")
    manifest.add_argument("--app-sig")
    manifest.add_argument("--windows-publisher")
    manifest.add_argument("--windows-thumbprint")
    manifest.add_argument("--macos-team-id")
    manifest.add_argument("--notary-submission")
    manifest.add_argument("--out", required=True)
    manifest.set_defaults(func=command_manifest)

    claims = sub.add_parser("claims", help="write the release claims ledger")
    claims.add_argument("--version", required=True)
    claims.add_argument("--channel", default="stable")
    claims.add_argument("--artifacts")
    claims.add_argument("--windows-signed", default="false")
    claims.add_argument("--windows-publisher")
    claims.add_argument("--windows-signature")
    claims.add_argument("--macos-team-id")
    claims.add_argument("--notarized", default="false")
    claims.add_argument("--notary-submission")
    claims.add_argument("--updater", default="false")
    claims.add_argument("--sbom", action="append")
    claims.add_argument("--notes", action="append")
    claims.add_argument("--out", required=True)
    claims.set_defaults(func=command_claims)

    gate = sub.add_parser("gate", help="refuse an unsigned/incomplete stable release")
    gate.add_argument("--claims", required=True)
    gate.add_argument("--channel", default="stable")
    gate.set_defaults(func=command_gate)

    args = parser.parse_args(argv)
    if args.command == "manifest" and args.rollout is not None and not 0 <= args.rollout <= 100:
        raise SystemExit("--rollout must be between 0 and 100")
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
