#!/usr/bin/env python3
"""Check the digests of a downloaded Agentic-EDA release and unpack the layouts.

Runs INSIDE the pinned, network-less container (see container.sh): every byte it
reads comes from an untrusted download, so it trusts nothing the manifest says
about paths or sizes. Output names are rebuilt from validated asset names, and
decompression stops at the size the manifest announces.

Three independent digests are compared for every layout file:

  manifest.json           gzip_sha256 (asset) and sha256 (unpacked), with sizes
  SHA256SUMS / .raw       the release's own checksum lists (asset / unpacked)
  release assets JSON     the GitHub asset digests pinned in this repository

Exit status: 0 when every check matches, 1 when any differs, 2 on usage error.
"""

import argparse
import gzip
import hashlib
import json
import os
import re
import sys

CHUNK = 1 << 20
ASSET_RE = re.compile(r"^[a-z0-9]+-[a-z0-9_]+\.(def|v)\.gz$")
ID_RE = re.compile(r"^[a-z0-9]+-[a-z0-9_]+$")
KINDS = ("def", "v")
MANIFEST_NAME = "manifest.json"
SUMS_NAME = "SHA256SUMS"
SUMS_RAW_NAME = "SHA256SUMS.raw"


class CheckError(Exception):
    """A file could not be read or unpacked."""


def sha256_file(path):
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as handle:
        while True:
            block = handle.read(CHUNK)
            if not block:
                break
            digest.update(block)
            size += len(block)
    return digest.hexdigest(), size


def unpack_gzip(path, out_path, expected_bytes):
    """Stream-gunzip `path` into `out_path`; refuse more than `expected_bytes`."""
    digest = hashlib.sha256()
    size = 0
    tmp_path = out_path + ".part"
    try:
        with gzip.open(path, "rb") as source, open(tmp_path, "wb") as sink:
            while True:
                block = source.read(CHUNK)
                if not block:
                    break
                size += len(block)
                if size > expected_bytes:
                    raise CheckError(
                        "unpacks larger than the announced %d bytes" % expected_bytes
                    )
                digest.update(block)
                sink.write(block)
        os.replace(tmp_path, out_path)
    except Exception:
        if os.path.exists(tmp_path):
            os.remove(tmp_path)
        raise
    return digest.hexdigest(), size


def read_sums(path):
    sums = {}
    with open(path, "r", encoding="utf-8") as handle:
        for line in handle:
            parts = line.split()
            if len(parts) == 2 and re.fullmatch(r"[0-9a-f]{64}", parts[0]):
                if parts[1] in sums:
                    raise CheckError("%s names %s twice" % (path, parts[1]))
                sums[parts[1]] = parts[0]
    return sums


def layout_ids(manifest):
    ids = []
    for design in manifest["designs"]:
        design_id = design["id"]
        if not ID_RE.match(design_id) or design_id in ids:
            raise CheckError("bad or repeated design id %r" % design_id)
        ids.append(design_id)
    return ids


def file_record(design, kind, args, sums, sums_raw, pinned, pinned_sizes, unpacked_dir):
    design_id = design["id"]
    entry = design["files"][kind]
    asset = "%s.%s.gz" % (design_id, kind)
    if not ASSET_RE.match(asset):
        raise CheckError("asset name %r is not accepted" % asset)
    record = {
        "id": design_id,
        "kind": kind,
        "asset": asset,
    }
    problems = []

    announced_asset = entry.get("asset")
    if announced_asset != asset:
        problems.append("manifest names asset %r" % announced_asset)

    asset_path = os.path.join(args.downloads, asset)
    record["gzip_bytes"] = entry.get("gzip_bytes")
    record["gzip_sha256"] = entry.get("gzip_sha256")
    record["bytes"] = entry.get("bytes")
    record["sha256"] = entry.get("sha256")

    try:
        gzip_digest, gzip_size = sha256_file(asset_path)
    except OSError as error:
        record["status"] = "unreadable"
        record["problems"] = ["%s: %s" % (asset, error.strerror)]
        return record

    try:
        out_path = os.path.join(unpacked_dir, "%s.%s" % (design_id, kind))
        raw_digest, raw_size = unpack_gzip(asset_path, out_path, entry["bytes"])
    except (OSError, EOFError, CheckError) as error:
        record["status"] = "unreadable"
        record["problems"] = ["%s: %s" % (asset, error)]
        return record

    record["unpacked_path"] = out_path
    record["observed"] = {
        "gzip_bytes": gzip_size,
        "gzip_sha256": gzip_digest,
        "bytes": raw_size,
        "sha256": raw_digest,
    }
    record["checks"] = {
        "manifest": {
            "gzip_bytes": gzip_size == entry["gzip_bytes"],
            "gzip_sha256": gzip_digest == entry["gzip_sha256"],
            "bytes": raw_size == entry["bytes"],
            "sha256": raw_digest == entry["sha256"],
        },
        "release_checksum_lists": {
            "SHA256SUMS_gzip_sha256": sums.get(asset) == gzip_digest,
            "SHA256SUMS.raw_sha256": sums_raw.get("%s.%s" % (design_id, kind))
            == raw_digest,
        },
        "github_asset_digest": {
            "gzip_sha256": pinned.get(asset) == gzip_digest,
            "size": pinned_sizes.get(asset) == gzip_size,
        },
    }
    flat = [value for group in record["checks"].values() for value in group.values()]
    record["status"] = "match" if all(flat) and not problems else "mismatch"
    record["problems"] = problems + [
        "%s: %s" % (group, name)
        for group, checks in record["checks"].items()
        for name, okay in checks.items()
        if not okay
    ]
    return record


def other_asset_record(name, downloads, pinned, pinned_sizes):
    path = os.path.join(downloads, name)
    record = {"asset": name}
    try:
        digest, size = sha256_file(path)
    except OSError as error:
        record["status"] = "unreadable"
        record["problems"] = [error.strerror]
        return record
    record["observed"] = {"bytes": size, "sha256": digest}
    record["checks"] = {
        "github_asset_digest": {
            "sha256": pinned.get(name) == digest,
            "size": pinned_sizes.get(name) == size,
        }
    }
    okay = all(record["checks"]["github_asset_digest"].values())
    record["status"] = "match" if okay else "mismatch"
    record["problems"] = [] if okay else ["%s differs" % name]
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--downloads", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--pinned", required=True)
    parser.add_argument("--only", default=None)
    args = parser.parse_args()

    with open(os.path.join(args.downloads, MANIFEST_NAME), encoding="utf-8") as fh:
        manifest = json.load(fh)
    with open(args.pinned, encoding="utf-8") as fh:
        pinned_doc = json.load(fh)
    pinned = {a["name"]: a["sha256"] for a in pinned_doc["assets"]}
    pinned_sizes = {a["name"]: a["size"] for a in pinned_doc["assets"]}

    ids = layout_ids(manifest)
    if manifest.get("release_tag") != pinned_doc["tag"]:
        print("manifest tag differs from the pinned release", file=sys.stderr)
        return 1

    try:
        sums = read_sums(os.path.join(args.downloads, SUMS_NAME))
        sums_raw = read_sums(os.path.join(args.downloads, SUMS_RAW_NAME))
    except (OSError, CheckError) as error:
        print("checksum lists unreadable: %s" % error, file=sys.stderr)
        return 1

    unpacked_dir = os.path.join(args.out, "unpacked")
    os.makedirs(unpacked_dir, exist_ok=True)

    wanted = set((ids if args.only is None else args.only.split(",")))
    unknown = wanted - set(ids)
    if unknown:
        print("unknown design ids: %s" % ", ".join(sorted(unknown)), file=sys.stderr)
        return 2

    records = []
    for design in manifest["designs"]:
        if design["id"] not in wanted:
            continue
        for kind in KINDS:
            records.append(
                file_record(
                    design,
                    kind,
                    args,
                    sums,
                    sums_raw,
                    pinned,
                    pinned_sizes,
                    unpacked_dir,
                )
            )

    # The checksum lists cover the whole release, whatever --only selects.
    layout_names = {"%s.%s.gz" % (i, k) for i in ids for k in KINDS}
    listed = set(sums)
    listed_raw = set(sums_raw)
    coverage = {
        "SHA256SUMS_names_exactly_the_layout_assets": listed == layout_names,
        "SHA256SUMS.raw_names_exactly_the_unpacked_layouts": listed_raw
        == {name[:-3] for name in layout_names},
        "pinned_release_covers_the_layout_assets": layout_names <= set(pinned),
    }

    others = [
        other_asset_record(asset["name"], args.downloads, pinned, pinned_sizes)
        for asset in pinned_doc["assets"]
        if asset["name"] not in layout_names
    ]

    statuses = [r["status"] for r in records] + [r["status"] for r in others]
    result = {
        "schema_version": 1,
        "release_tag": manifest["release_tag"],
        "manifest_sha256": pinned[MANIFEST_NAME],
        "layouts_checked": len(records) // 2,
        "layout_files_checked": len(records),
        "digest_checks": sum(
            len(group) for r in records for group in r["checks"].values()
        ),
        "all_match": all(s == "match" for s in statuses) and all(coverage.values()),
        "checksum_list_coverage": coverage,
        "files": records,
        "release_files": others,
    }
    out_path = os.path.join(args.out, "digests.json")
    with open(out_path, "w", encoding="utf-8") as fh:
        json.dump(result, fh, indent=1, sort_keys=True)
        fh.write("\n")

    for record in records + others:
        print("%-28s %s" % (record.get("asset", "?"), record["status"]))
        for problem in record.get("problems", []):
            print("    ! %s" % problem)
    for name, okay in coverage.items():
        print("%-28s %s" % (name, "match" if okay else "mismatch"))
    print("wrote %s" % out_path)
    return 0 if result["all_match"] else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, CheckError) as exc:
        print("verify_digests: %s: %s" % (type(exc).__name__, exc), file=sys.stderr)
        sys.exit(2)
