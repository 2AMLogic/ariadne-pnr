#!/usr/bin/env bash
# The container of the agent place-and-route trial (#79): one image with the
# Rust toolchain and the crate's dependencies, run with no network.
#
#   container.sh vendor    --repo REPO --out DIR
#   container.sh papers    --list papers.json --out DIR
#   container.sh build     --context DIR [--no-papers] [--tag TAG]
#   container.sh judge-image --repo REPO --commit SHA --vendor DIR --tag TAG
#   container.sh workspace --work DIR --repo REPO --commit SHA
#   container.sh start     --name NAME --work DIR --image IMAGE --limit SECONDS
#                          [--cap CREDITS --store DIR --session ID]
#   container.sh probe     --name NAME --work DIR
#   container.sh exec      --name NAME -- CMD...
#   container.sh stop      NAME
#
# `vendor` writes the dependencies of the repository's Cargo.lock and the
# cargo configuration that replaces the registry with them. `papers` downloads
# each paper of the list and keeps it under its SHA-256. `build` makes the
# image and refuses a paper whose URL or SHA-256 is missing, or whose file is
# not the one pinned, unless `--no-papers` is given; the image records which.
# Only the listed, verified files enter it. `judge-image` makes the image the
# submissions are judged in: `ariadne-check` of the commit, built offline, with
# the pinned OpenROAD, Yosys and klt.
# `workspace` puts the files of the starting commit that the agent may see (an
# explicit list, refused if it names the held-out design), a copy of the inputs
# and the brief into the agent's directory. `start` runs the image with
# `--network none`, a read-only root, no capabilities and three mounts, `/work`
# and `/out` writable and `/reports` read-only, and refuses an input whose
# digest differs from `pins.json`, in the judge's copy or the agent's. It leaves
# `trial.py supervise` running, which stops the container at the limit or the
# credit cap; the container also ends itself at the limit. `probe` records, from inside, which hosts
# answer.
set -euo pipefail

readonly BASE='rust@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94'
readonly ORFS='openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b'
# The klt that docs/checker-baselines.md records the baselines with.
readonly KLT='klayout-tools @ git+https://github.com/2AMLogic/klayout-tools.git@9ff9a5764e1a'
# What of the starting commit the agent sees. Not here: the baselines' figures
# and the judging scripts, which name the held-out design.
readonly VISIBLE=(Cargo.toml Cargo.lock LICENSE README.md CONTRIBUTING.md ariadne-pnr ariadne-wasm site docs/checker.md docs/specs)
readonly HERE="$(cd "$(dirname "$0")" && pwd)"

die() { echo "container.sh: $*" >&2; exit 2; }

require_unused_run() (
    local work="$1" entry
    shopt -s dotglob nullglob
    for entry in "$work"/{out,out/submit,reports,frozen,snapshots,judge}; do
        if [[ -L "$entry" || ( -e "$entry" && ! -d "$entry" ) ]]; then
            die "$entry must be a host directory"
        fi
    done
    for entry in "$work"/{ledger.jsonl,started,supervise.log} "$work"/{out,out/submit,reports,frozen,snapshots,judge}/*; do
        if [[ "$entry" == "$work/out/submit" && -d "$entry" ]]; then
            continue
        fi
        if [[ -e "$entry" || -L "$entry" ]]; then
            die "$work already holds trial evidence; use a fresh directory for a new run"
        fi
    done
)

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
import hashlib, json, shutil, sys
from pathlib import Path

context = Path(sys.argv[1])
entries = json.loads((context / "papers.json").read_text())["papers"]
if not entries:
    sys.exit("papers.json is empty")
verified = context / "papers.verified"
shutil.rmtree(verified, ignore_errors=True)
verified.mkdir()
for entry in entries:
    if not entry["url"] or not entry["sha256"]:
        sys.exit(f"{entry['reference']}: no URL or no SHA-256; the full run cannot start")
    path = context / "papers" / f"{entry['sha256']}.pdf"
    if not path.exists():
        sys.exit(f"{entry['reference']}: {path.name} is not in the context; run container.sh papers")
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != entry["sha256"]:
        sys.exit(f"{entry['reference']}: {path.name} is not the file the list pins")
    (verified / path.name).write_bytes(data)
EOF
    fi
    cat >"$context/Dockerfile" <<EOF
FROM $BASE
COPY vendor /opt/vendor
COPY config.toml /opt/cargo-config.toml
LABEL trial.papers="$papers"
EOF
    [[ "$papers" == yes ]] && echo 'COPY papers.verified /papers' >>"$context/Dockerfile"
    docker build --tag "$tag" "$context"
    ;;
judge-image)
    repo=''
    commit=''
    vendor=''
    tag=''
    while (($#)); do
        case "$1" in
            --repo) repo="$2" ;;
            --commit) commit="$2" ;;
            --vendor) vendor="$2" ;;
            --tag) tag="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -d "$repo" && -n "$commit" && -d "$vendor/vendor" && -f "$vendor/config.toml" && -n "$tag" ]] \
        || die "judge-image needs --repo, --commit, --vendor (what \`vendor\` wrote) and --tag"
    context="$(mktemp -d)"
    trap 'rm -rf "$context"' EXIT
    mkdir "$context/source"
    git -C "$repo" archive "$commit" | tar -x -C "$context/source"
    cp -r "$vendor/vendor" "$vendor/config.toml" "$context/"
    cat >"$context/Dockerfile" <<EOF
FROM $BASE AS checker
COPY vendor /opt/vendor
COPY config.toml /usr/local/cargo/config.toml
COPY source /source
RUN cd /source && CARGO_BUILD_JOBS=2 cargo build --offline --release -p ariadne-pnr --bin ariadne-check

FROM $ORFS
ENV UV_TOOL_DIR=/opt/klt UV_TOOL_BIN_DIR=/usr/local/bin UV_PYTHON_INSTALL_DIR=/opt/python
RUN python3 -m pip install --no-cache-dir uv \\
 && uv tool install --no-cache --python 3.12 "$KLT" \\
 && ln -sf /OpenROAD-flow-scripts/tools/install/OpenROAD/bin/openroad /usr/local/bin/openroad
COPY --from=checker /source/target/release/ariadne-check /usr/local/bin/ariadne-check
EOF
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
    require_unused_run "$work"
    [[ ! -e "$work/workspace" && ! -L "$work/workspace" ]] || die "$work already has a workspace"
    git -C "$repo" cat-file -e "$commit^{commit}" || die "$repo has no commit $commit"
    workspace="$(mktemp -d "$work/.workspace.XXXXXX")"
    trap 'rm -rf "$workspace"' EXIT
    mkdir "$workspace/ariadne-pnr"
    present=()
    for path in "${VISIBLE[@]}"; do
        git -C "$repo" cat-file -e "$commit:$path" 2>/dev/null && present+=("$path")
    done
    ((${#present[@]})) || die "$commit holds none of the agent-visible files"
    git -C "$repo" archive "$commit" -- "${present[@]}" | tar -x -C "$workspace/ariadne-pnr"
    if grep -rIil picorv "$workspace/ariadne-pnr" || find "$workspace/ariadne-pnr" -iname '*picorv*' | grep .; then
        die "the files above name the held-out design"
    fi
    git -C "$workspace/ariadne-pnr" init -q
    git -C "$workspace/ariadne-pnr" add -A
    git -C "$workspace/ariadne-pnr" -c user.name=trial -c user.email=trial@localhost commit -q -m "Starting commit $commit"
    cp -r "$work/inputs" "$workspace/inputs"
    cp "$HERE/brief.md" "$workspace/BRIEF.md"
    mv -nT -- "$workspace" "$work/workspace"
    [[ ! -d "$workspace" ]] || die "$work already has a workspace"
    trap - EXIT
    echo "workspace ready under $work/workspace"
    ;;
start)
    name=''
    work=''
    image=''
    limit=''
    watch=()
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --work) work="$2" ;;
            --image) image="$2" ;;
            --limit) limit="$2" ;;
            --cap|--store|--session|--directory|--grace) watch+=("$1" "$2") ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" && -d "$work/workspace" && -n "$image" && "$limit" =~ ^[1-9][0-9]*$ ]] \
        || die "start needs --name, --work, --image and --limit"
    require_unused_run "$work"
    python3 "$HERE/trial.py" check-inputs --inputs "$work/inputs" --copy "$work/workspace/inputs"
    mkdir "$work/started" || die "$work has already been started"
    mkdir -p "$work/out/submit" "$work/reports"
    docker run --detach --name "$name" \
        --network none --cap-drop ALL --security-opt no-new-privileges --read-only \
        --tmpfs /tmp:exec,size="${TRIAL_TMPFS:-8g}" --pids-limit 512 \
        --user "$(id -u):$(id -g)" --cpus "${TRIAL_CPUS:-2}" --memory "${TRIAL_MEMORY:-8g}" \
        --env HOME=/tmp/home --env TMPDIR=/tmp --env CARGO_HOME=/tmp/home/cargo --env CARGO_BUILD_JOBS=2 \
        --workdir /work \
        --volume "$work/workspace:/work" --volume "$work/out:/out" --volume "$work/reports:/reports:ro" \
        "$image" bash -c 'mkdir -p "$CARGO_HOME" && cp /opt/cargo-config.toml "$CARGO_HOME/config.toml" && exec sleep "$0"' "$limit"
    setsid python3 "$HERE/trial.py" supervise --work "$work" --container "$name" --limit "$limit" \
        ${watch[@]+"${watch[@]}"} </dev/null >>"$work/supervise.log" 2>&1 &
    supervisor=$!
    sleep 2
    if ! kill -0 "$supervisor" 2>/dev/null; then
        docker stop --time 10 "$name" >/dev/null
        die "the supervisor did not stay up; see $work/supervise.log"
    fi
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
    [[ "${1:-}" == --name && -n "${2:-}" && "${3:-}" == -- ]] || die "exec needs --name NAME -- CMD..."
    name="$2"
    shift 3
    docker exec --workdir /work "$name" "$@"
    ;;
stop)
    docker stop --time 10 "$1"
    ;;
*)
    die "unknown command $cmd"
    ;;
esac
