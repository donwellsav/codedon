#!/usr/bin/env python3
"""Produce the Phase B1 semantic-replay fixture from the **old repo's own Python ranker**.

This is the independent side of gate G2 (research docs/research/b1-library-stack.md §13): the old
product's `tools/studio.py` contains the same ranker the old Rust engine ported, so a dump from it
is the reference the Rust port is compared against. The script only reads the old repo; it never
writes there.

    python tools/b1_reference_dump.py --root "../scraplibrary" > crates/library/tests/fixtures/search_parity.json

The output shape is intentionally narrow (counts, facets, ids, scores, matched terms, and the
record fields the old detail route exposed) so a mismatch names a field, not a blob.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

QUERIES = [
    "pdf",
    "parsers",
    "audio dsp",
    "docx word",
    "gpu",
    "PDF",
    "craft-aaf",
    "the",
    "",
    "  ",
    "a",
    "pdf !!!",
    "unsafe",
    "font",
]

FILTERS = [
    {"kind": "crate"},
    {"kind": "part"},
    {"kind": "doc"},
    {"category": "parsers"},
    {"category": "media", "kind": "crate"},
    {"build": "pass"},
    {"build": "n/a"},
    {"kind": "crate", "category": "agents"},
]

PAGES = [
    {"offset": 0, "limit": 24},
    {"offset": 100, "limit": 100},
]


def payload_hash(entry: dict) -> str | None:
    files = entry.get("files") or []
    manifest = sorted(
        (item.get("path", "").replace("\\", "/"), item.get("sha256", "")) for item in files
    )
    if not manifest:
        return None
    digest = hashlib.sha256()
    for path, sha in manifest:
        digest.update(f"{path}:{sha}\n".encode())
    return digest.hexdigest()


def record(entry: dict, catalog) -> dict:
    public = catalog.public_entry(entry)
    return {
        "id": entry["id"],
        "kind": entry["kind"],
        "category": entry.get("category"),
        "title": public.get("title"),
        "summary": public.get("summary"),
        "tags": list(public.get("tags") or []),
        "highlight": bool(public.get("highlight")),
        "language": public.get("language"),
        "entry": public.get("entry"),
        "package": public.get("package"),
        "dir": public.get("dir"),
        "closure": list(public.get("closure") or []),
        "deps": list(public.get("deps") or []),
        "license": public.get("license"),
        "notes": public.get("notes"),
        "lines": public.get("lines"),
        "tests": public.get("tests"),
        "file_count": public.get("file_count"),
        "bytes": public.get("bytes"),
        "scrap_path": public.get("scrap_path"),
        "source": public.get("source"),
        "build": public.get("build"),
        "payload_hash": payload_hash(entry),
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default="../scraplibrary")
    args = parser.parse_args()
    root = Path(args.root).resolve()
    sys.path.insert(0, str(root / "tools"))
    import studio  # noqa: PLC0415 - the old repo's module is the reference implementation

    catalog = studio.Catalog(str(root / "catalog" / "catalog.json"))
    pages = []
    for query in QUERIES:
        for filters in [{}] + FILTERS:
            for page in PAGES:
                payload = catalog.search(
                    query,
                    filters.get("kind", ""),
                    filters.get("category", ""),
                    filters.get("build", ""),
                    page["offset"],
                    page["limit"],
                )
                pages.append(
                    {
                        "request": {
                            "query": query,
                            "kind": filters.get("kind", ""),
                            "category": filters.get("category", ""),
                            "build": filters.get("build", ""),
                            "offset": page["offset"],
                            "limit": page["limit"],
                        },
                        "total": payload["total"],
                        "returned": payload["returned"],
                        "has_more": payload["has_more"],
                        "counts": payload["counts"],
                        "facets": payload["facets"],
                        "results": [
                            {
                                key: row.get(key)
                                for key in (
                                    "id",
                                    "kind",
                                    "category",
                                    "title",
                                    "license",
                                    "build",
                                    "build_checked_at",
                                    "closure_size",
                                    "file_count",
                                    "lines",
                                    "score",
                                    "matched",
                                    "highlight",
                                    "language",
                                    "tags",
                                )
                            }
                            for row in payload["results"]
                        ],
                    }
                )
    ids = sorted(entry["id"] for entry in catalog.entries)
    public_full = {
        entry_id: catalog.public_entry(catalog.by_id[entry_id])
        for entry_id in ids[:8] + ids[-8:]
    }
    document = {
        "format": "codedon-b1-search-parity/1",
        "reference": "scraplibrary tools/studio.py Catalog.search (the old engine's Python port)",
        "pages": pages,
        "records": [record(catalog.by_id[entry_id], catalog) for entry_id in ids],
        "public_entries": public_full,
        "counts": {
            "entries": len(catalog.entries),
            "kinds": dict(catalog.kind_counts),
            "categories": catalog.categories,
            "kind_counts": dict(catalog.kind_counts),
            "category_counts": dict(catalog.category_counts),
        },
        "licences": {
            name: sum(1 for entry in catalog.entries if entry.get("license") == name)
            for name in sorted({entry.get("license") for entry in catalog.entries})
        },
    }
    json.dump(document, sys.stdout, indent=1, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
