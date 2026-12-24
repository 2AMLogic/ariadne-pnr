#!/usr/bin/env bash
# Download the assets of one Agentic-EDA release into a scratch directory.
# This is the only step with network access; it uses the pinned asset list
# (names, sizes and GitHub's own digests) and never runs anything downloaded.
#
#   scripts/agentic-eda/download.sh DOWNLOAD_DIR [TAG]
set -euo pipefail

readonly ASSETS="${BASH_SOURCE[0]%/*}/release-v1.0.0.assets.json"

if (($# < 1 || $# > 2)); then
    echo "usage: download.sh DOWNLOAD_DIR [TAG]" >&2
    exit 2
fi
dir=$1
tag=${2:-v1.0.0}
mkdir -p "$dir"

python3 - "$ASSETS" "$dir" "$tag" <<'PY'
import json, os, sys, time, urllib.request

assets_path, directory, tag = sys.argv[1:]
pinned = json.load(open(assets_path, encoding="utf-8"))
if tag != pinned["tag"]:
    sys.exit("the pinned asset list is for %s, not %s" % (pinned["tag"], tag))
base = "https://github.com/%s/releases/download/%s/" % (pinned["repository"], tag)
for asset in pinned["assets"]:
    target = os.path.join(directory, asset["name"])
    if os.path.exists(target) and os.path.getsize(target) == asset["size"]:
        print("present  %s" % asset["name"])
        continue
    partial = target + ".part"
    for attempt in range(1, 6):
        try:
            urllib.request.urlretrieve(base + asset["name"], partial)
            break
        except OSError as error:
            print("retry %d for %s: %s" % (attempt, asset["name"], error), file=sys.stderr)
            time.sleep(3 * attempt)
    else:
        sys.exit("download failed: %s" % asset["name"])
    os.replace(partial, target)
    print("fetched  %s" % asset["name"])
PY
