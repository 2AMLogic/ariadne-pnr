#!/usr/bin/env bash
# The container of the agent place-and-route trial (#79): one image with the
# Rust toolchain and the crate's dependencies, run with no network.
#
#   container.sh vendor    --repo REPO --out DIR
#   container.sh papers    --list papers.json --out DIR
#   container.sh build     --context DIR [--no-papers] [--tag TAG]
#   container.sh workspace --work DIR --repo REPO --commit SHA
#   container.sh start     --name NAME --work DIR --image IMAGE
#   container.sh probe     --name NAME --work DIR
#   container.sh exec      --name NAME -- CMD...
#   container.sh stop      --name NAME
#
# `vendor` writes the dependencies of the repository's Cargo.lock and the
# cargo configuration that replaces the registry with them. `papers` downloads
# each paper of the list and keeps it under its SHA-256. `build` makes the
# image and refuses a paper whose URL or SHA-256 is missing, or whose file is
# not the one pinned, unless `--no-papers` is given; the image records which.
# `workspace` puts the repository at the starting commit, a copy of the inputs
# and the brief into the agent's directory. `start` runs the image with
# `--network none`, a read-only root, no capabilities and three mounts, `/work`
# and `/out` writable and `/reports` read-only, and refuses an input whose
# digest differs from `pins.json`. `probe` records, from inside, which hosts
# answer.
set -euo pipefail

readonly BASE='rust@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94'
readonly HERE="$(cd "$(dirname "$0")" && pwd)"

die() { echo "container.sh: $*" >&2; exit 2; }

cmd="${1:-}"
[[ -n "$cmd" ]] || die "no command given"
shift

case "$cmd" in
vendor)
    repo=''
    out=''
    while (($#)); do
        case "$1" in
            --repo) repo="$2" ;;
            --out) out="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -d "$repo" && -n "$out" ]] || die "vendor needs --repo and --out"
    mkdir -p "$out"
    (cd "$repo" && cargo vendor --quiet "$out/vendor")
    cat >"$out/config.toml" <<'EOF'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "/opt/vendor"
EOF
    echo "vendored into $out/vendor"
    ;;
papers)
    list=''
    out=''
    while (($#)); do
        case "$1" in
            --list) list="$2" ;;
            --out) out="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -f "$list" && -n "$out" ]] || die "papers needs --list and --out"
    mkdir -p "$out"
    python3 - "$list" "$out" <<'EOF'
import hashlib, json, sys, urllib.request
from pathlib import Path

entries = json.loads(Path(sys.argv[1]).read_text())["papers"]
out = Path(sys.argv[2])
for entry in entries:
    if not entry["url"] or not entry["sha256"]:
        sys.exit(f"{entry['reference']}: no URL or no SHA-256; pin it first")
    target = out / f"{entry['sha256']}.pdf"
    if not target.exists():
        target.write_bytes(urllib.request.urlopen(entry["url"], timeout=60).read())
    found = hashlib.sha256(target.read_bytes()).hexdigest()
    if found != entry["sha256"]:
        sys.exit(f"{entry['reference']}: SHA-256 {found}, the list pins {entry['sha256']}")
EOF
    ;;
build)
    context=''
    tag='agent-pnr:dev'
    papers=yes
    while (($#)); do
        case "$1" in
            --context) context="$2" ;;
            --tag) tag="$2" ;;
            --no-papers) papers=no; shift; continue ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -d "$context/vendor" && -f "$context/config.toml" ]] || die "build needs --context with vendor/ and config.toml"
    if [[ "$papers" == yes ]]; then
        python3 - "$context" <<'EOF'
import hashlib, json, sys
from pathlib import Path

context = Path(sys.argv[1])
entries = json.loads((context / "papers.json").read_text())["papers"]
if not entries:
    sys.exit("papers.json is empty")
for entry in entries:
    if not entry["url"] or not entry["sha256"]:
        sys.exit(f"{entry['reference']}: no URL or no SHA-256; the full run cannot start")
    path = context / "papers" / f"{entry['sha256']}.pdf"
    if not path.exists():
        sys.exit(f"{entry['reference']}: {path.name} is not in the context; run container.sh papers")
EOF
    fi
    cat >"$context/Dockerfile" <<EOF
FROM $BASE
COPY vendor /opt/vendor
COPY config.toml /opt/cargo-config.toml
LABEL trial.papers="$papers"
EOF
    [[ "$papers" == yes ]] && echo 'COPY papers /papers' >>"$context/Dockerfile"
    docker build --tag "$tag" "$context"
    ;;
workspace)
    work=''
    repo=''
    commit=''
    while (($#)); do
        case "$1" in
            --work) work="$2" ;;
            --repo) repo="$2" ;;
            --commit) commit="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -d "$work/inputs" && -d "$repo" && -n "$commit" ]] || die "workspace needs --work with inputs/, --repo and --commit"
    git -C "$repo" cat-file -e "$commit^{commit}" || die "$repo has no commit $commit"
    rm -rf "$work/workspace"
    mkdir -p "$work/workspace/ariadne-pnr"
    git -C "$repo" archive "$commit" | tar -x -C "$work/workspace/ariadne-pnr"
    git -C "$work/workspace/ariadne-pnr" init -q
    git -C "$work/workspace/ariadne-pnr" add -A
    git -C "$work/workspace/ariadne-pnr" -c user.name=trial -c user.email=trial@localhost commit -q -m "Starting commit $commit"
    cp -r "$work/inputs" "$work/workspace/inputs"
    cp "$HERE/brief.md" "$work/workspace/BRIEF.md"
    echo "workspace ready under $work/workspace"
    ;;
start)
    name=''
    work=''
    image=''
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --work) work="$2" ;;
            --image) image="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" && -d "$work/workspace" && -n "$image" ]] || die "start needs --name, --work and --image"
    mkdir -p "$work/out/submit" "$work/reports"
    python3 "$HERE/trial.py" check-inputs --inputs "$work/inputs"
    docker run --detach --name "$name" \
        --network none --cap-drop ALL --security-opt no-new-privileges --read-only \
        --tmpfs /tmp:exec,size="${TRIAL_TMPFS:-8g}" --pids-limit 512 \
        --user "$(id -u):$(id -g)" --cpus "${TRIAL_CPUS:-2}" --memory "${TRIAL_MEMORY:-8g}" \
        --env HOME=/tmp/home --env TMPDIR=/tmp --env CARGO_HOME=/tmp/home/cargo --env CARGO_BUILD_JOBS=2 \
        --workdir /work \
        --volume "$work/workspace:/work" --volume "$work/out:/out" --volume "$work/reports:/reports:ro" \
        "$image" bash -c 'mkdir -p "$CARGO_HOME" && cp /opt/cargo-config.toml "$CARGO_HOME/config.toml" && exec sleep infinity'
    ;;
probe)
    name=''
    work=''
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --work) work="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" && -n "$work" ]] || die "probe needs --name and --work"
    docker exec "$name" python3 -c '
import json, socket
probes = {}
for host in ("1.1.1.1", "github.com", "static.crates.io", "pypi.org"):
    try:
        socket.create_connection((host, 443), timeout=5).close()
        probes[host] = "reachable"
    except OSError as error:
        probes[host] = "unreachable: " + type(error).__name__
print(json.dumps(probes, indent=2))
' | tee "$work/probe.json"
    ;;
exec)
    name="$1"
    shift
    docker exec --workdir /work "$name" "$@"
    ;;
stop)
    docker stop --time 10 "$1"
    ;;
*)
    die "unknown command $cmd"
    ;;
esac
