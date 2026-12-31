#!/usr/bin/env bash
# The container of the agent place-and-route trial (#79): one image with the
# Rust toolchain and the crate's dependencies, run with no network.
#
#   container.sh vendor    --repo REPO --out DIR
#   container.sh papers    --list papers.json --out DIR
#   container.sh agent     --out DIR
#   container.sh build     --context DIR [--no-papers] [--agent] [--tag TAG]
#   container.sh judge-image --repo REPO --commit SHA --vendor DIR --tag TAG
#   container.sh workspace --work DIR --repo REPO --commit SHA
#   container.sh network   --name NAME [--remove]
#   container.sh proxy     --name NAME --network NET --image IMAGE --upstream URL --prefix PATH
#                          --key-file FILE --meter DIR [--cap CREDITS]
#   container.sh start     --name NAME --work DIR --image IMAGE --limit SECONDS [--network NET --agent]
#                          [--cap CREDITS --meter DIR | --cap CREDITS --store DIR --session ID]
#   container.sh probe     --name NAME --work DIR
#   container.sh exec      --name NAME -- CMD...
#   container.sh stop      NAME
#
# `vendor` writes the dependencies of the repository's Cargo.lock and the
# cargo configuration that replaces the registry with them. `papers` downloads
# each paper of the list and keeps it under its SHA-256. `agent` puts the
# agent harness into the build context, checked against `agent.json`. `build`
# makes the image and refuses a paper whose URL or SHA-256 is missing, or whose
# file is not the one pinned, unless `--no-papers` is given; the image records
# which. With `--agent`, the image holds the harness and `agent.sh`, which runs
# it; either way it holds `proxy.py`. Only the listed, verified files enter it.
# `judge-image` makes the image the submissions are judged in: `ariadne-check`
# of the commit, built offline, with the pinned OpenROAD, Yosys and klt.
# `workspace` puts the files of the starting commit that the agent may see (an
# explicit list, refused if it names the held-out design), a copy of the inputs
# and the brief into the agent's directory. `network` makes the internal Docker
# network of a run; `proxy` runs the reverse proxy on it, the only member with
# a route out, forwarding to one host its chat and model-list endpoints under
# one path prefix with the credential of a file it alone mounts, and metering
# every response into `meter.jsonl`.
# `start` runs the image with `--network none`, or on that network with
# `--network`, a read-only root, no capabilities and the mounts `/work`, `/out`
# writable, `/reports` read-only and, with `--agent`, `/harness` for what the
# harness records; it refuses an input whose digest differs from `pins.json`,
# in the judge's copy or the agent's. With `--agent` the container runs the
# agent on the brief; otherwise it sleeps and is worked through `exec`. It
# leaves `trial.py supervise` running, which stops the container at the limit
# or the credit cap, counted from the proxy's meter or the harness's store;
# the container also ends itself at the limit. `probe` records, from inside,
# which hosts answer, and whether the model answers through the proxy alone.
# `stop` stops the agent's container and its proxy.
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
    for entry in "$work"/{out,out/submit,reports,frozen,snapshots,judge,meter,harness}; do
        if [[ -L "$entry" || ( -e "$entry" && ! -d "$entry" ) ]]; then
            die "$entry must be a host directory"
        fi
    done
    for entry in "$work"/{ledger.jsonl,started,supervise.log,meter/meter.jsonl} "$work"/{out,out/submit,reports,frozen,snapshots,judge,harness}/*; do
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
agent)
    out=''
    while (($#)); do
        case "$1" in
            --out) out="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$out" ]] || die "agent needs --out"
    mkdir -p "$out"
    python3 - "$HERE/agent.json" "$out" <<'EOF'
import hashlib, json, sys, tarfile, urllib.request
from pathlib import Path

pin = json.loads(Path(sys.argv[1]).read_text())
out = Path(sys.argv[2])
package = out / pin["package"].rsplit("/", 1)[-1]
if not package.exists():
    package.write_bytes(urllib.request.urlopen(pin["package"], timeout=600).read())
found = hashlib.sha256(package.read_bytes()).hexdigest()
if found != pin["package_sha256"]:
    sys.exit(f"{package.name}: SHA-256 {found}, agent.json pins {pin['package_sha256']}")
with tarfile.open(package) as archive:
    data = archive.extractfile(pin["binary"]).read()
found = hashlib.sha256(data).hexdigest()
if found != pin["sha256"]:
    sys.exit(f"{pin['binary']}: SHA-256 {found}, agent.json pins {pin['sha256']}")
(out / "opencode").write_bytes(data)
(out / "opencode").chmod(0o755)
print(f"{pin['harness']} at {found}")
EOF
    ;;
build)
    context=''
    tag='agent-pnr:dev'
    papers=yes
    agent=no
    while (($#)); do
        case "$1" in
            --context) context="$2" ;;
            --tag) tag="$2" ;;
            --no-papers) papers=no; shift; continue ;;
            --agent) agent=yes; shift; continue ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -d "$context/vendor" && -f "$context/config.toml" ]] || die "build needs --context with vendor/ and config.toml"
    mkdir -p "$context/agent"
    install -m 644 "$HERE"/{proxy.py,budget.py,tokens.py} "$context/agent/"
    if [[ "$agent" == yes ]]; then
        python3 - "$HERE/agent.json" "$context/agent" <<'EOF'
import hashlib, json, sys
from pathlib import Path

pin = json.loads(Path(sys.argv[1]).read_text())
path = Path(sys.argv[2]) / "opencode"
if not path.exists():
    sys.exit(f"{path} is not in the context; run container.sh agent")
found = hashlib.sha256(path.read_bytes()).hexdigest()
if found != pin["sha256"]:
    sys.exit(f"opencode: SHA-256 {found}, agent.json pins {pin['sha256']}")
print(f"agent.json: {pin['harness']} at {found}, model {pin['model']}")
EOF
        install -m 755 "$HERE/agent.sh" "$context/agent/agent.sh"
        install -m 644 "$HERE/agent.json" "$context/agent/agent.json"
    fi
    if [[ "$papers" == yes ]]; then
        python3 - "$context" <<'EOF'
import hashlib, json, re, shutil, subprocess, sys, tempfile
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
    digest = entry["sha256"]
    if "excerpt" in entry:
        excerpt = entry["excerpt"]
        pages = excerpt["pdf_pages"]
        if not re.fullmatch(r"[1-9][0-9]*-[1-9][0-9]*", pages):
            sys.exit(f"{entry['reference']}: expected one PDF page range")
        # Extract from the bytes just checked. A journal issue stays on the host.
        with tempfile.TemporaryDirectory() as tmp:
            issue = Path(tmp) / "issue.pdf"
            issue.write_bytes(data)
            article = Path(tmp) / "article.pdf"
            subprocess.run(["qpdf", "--empty", "--deterministic-id", "--pages", str(issue),
                            pages, "--", str(article)], check=True)
            data = article.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        if digest != excerpt["sha256"]:
            sys.exit(f"{entry['reference']}: the extracted pages differ from the pin")
    (verified / f"{digest}.pdf").write_bytes(data)
EOF
    fi
    cat >"$context/Dockerfile" <<EOF
FROM $BASE
COPY vendor /opt/vendor
COPY config.toml /opt/cargo-config.toml
COPY agent/proxy.py agent/budget.py agent/tokens.py /opt/agent/
LABEL trial.papers="$papers" trial.agent="$agent"
EOF
    [[ "$papers" == yes ]] && echo 'COPY papers.verified /papers' >>"$context/Dockerfile"
    if [[ "$agent" == yes ]]; then
        printf 'COPY agent/opencode /opt/agent/opencode\nCOPY agent/agent.sh /opt/agent/agent.sh\nCOPY agent/agent.json /opt/agent/agent.json\n' >>"$context/Dockerfile"
    fi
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
network)
    name=''
    remove=no
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --remove) remove=yes; shift; continue ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" ]] || die "network needs --name"
    # The agent's network, with no route out, and the proxy's, with one: Docker
    # attaches no container to both the default bridge and a network of its own.
    if [[ "$remove" == yes ]]; then
        docker network rm "agent-pnr-$name" "agent-pnr-$name-out"
    else
        docker network create --internal "agent-pnr-$name" >/dev/null
        docker network create "agent-pnr-$name-out" >/dev/null
        echo "agent-pnr-$name"
    fi
    ;;
proxy)
    name=''
    network=''
    image=''
    upstream=''
    prefix='/api/coding/paas/v4'
    key=''
    meter=''
    cap_args=()
    cap_label=uncapped
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --network) network="$2" ;;
            --image) image="$2" ;;
            --upstream) upstream="$2" ;;
            --prefix) prefix="$2" ;;
            --key-file) key="$2" ;;
            --meter) meter="$2" ;;
            --cap)
                [[ "$2" =~ ^[1-9][0-9]*$ ]] || die "--cap needs a positive whole number of credits"
                cap_args=(--cap "$2")
                cap_label="$2"
                ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" && -n "$network" && -n "$image" && -n "$upstream" && -f "$key" && -n "$meter" ]] \
        || die "proxy needs --name, --network, --image, --upstream, --key-file and --meter"
    docker network inspect "$network" "$network-out" >/dev/null || die "$network is no network of container.sh network"
    mkdir -p "$meter"
    # On the network with a route out, then on the run's own, where the agent
    # finds it as `model`.
    docker run --detach --name "$name-proxy" --label "trial.credit-cap=$cap_label" --network "$network-out" \
        --cap-drop ALL --security-opt no-new-privileges --read-only --tmpfs /tmp --pids-limit 64 \
        --cpus 1 --memory 512m --user "$(id -u):$(id -g)" \
        --volume "$(readlink -f "$key"):/run/proxy/key:ro" --volume "$(readlink -f "$meter"):/run/proxy/meter" \
        "$image" python3 -B /opt/agent/proxy.py --upstream "$upstream" --prefix "$prefix" \
            --key-file /run/proxy/key --meter /run/proxy/meter "${cap_args[@]}"
    docker network connect --alias model "$network" "$name-proxy"
    ;;
start)
    name=''
    work=''
    image=''
    limit=''
    network='none'
    agent=no
    model=''
    proxy='http://model:8080/api/coding/paas/v4'
    upstream='https://api.z.ai'
    watch=()
    cap=''
    meter=''
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --work) work="$2" ;;
            --image) image="$2" ;;
            --limit) limit="$2" ;;
            --network) network="$2" ;;
            --model) model="$2" ;;
            --proxy) proxy="$2" ;;
            --upstream) upstream="$2" ;;
            --agent) agent=yes; shift; continue ;;
            --cap) cap="$2"; watch+=("$1" "$2") ;;
            --meter) meter="$2"; watch+=("$1" "$2") ;;
            --store|--session|--directory|--grace) watch+=("$1" "$2") ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" && -d "$work/workspace" && -n "$image" && "$limit" =~ ^[1-9][0-9]*$ ]] \
        || die "start needs --name, --work, --image and --limit"
    [[ "$agent" == no || "$network" != none ]] || die "--agent needs --network: the model is reached through the proxy"
    if [[ "$network" != none ]]; then
        [[ "$(docker network inspect --format '{{.Internal}}' "$network")" == true ]] \
            || die "$network is not an internal network; make one with container.sh network"
    fi
    if [[ "$network" != none && -n "$cap" ]]; then
        [[ -n "$meter" && "$proxy" == 'http://model:8080/api/coding/paas/v4' ]] \
            || die "a networked credit cap needs --meter and the trial proxy"
        [[ "$(docker network inspect --format '{{range .Containers}}{{println .Name}}{{end}}' "$network")" == "$name-proxy" ]] \
            || die "the trial proxy must be the only member of the run network before launch"
        proxy_budget="$(docker inspect --format '{{index .Config.Labels "trial.credit-cap"}} {{range .Mounts}}{{if eq .Destination "/run/proxy/meter"}}{{.Source}}{{end}}{{end}}' "$name-proxy")"
        [[ "$proxy_budget" == "$cap $(readlink -f "$meter")" ]] || die "--cap and --meter must match the running proxy"
        python3 "$HERE/budget.py" "$meter" --cap "$cap" || die "the proxy has no matching fresh hard cap"
    fi
    require_unused_run "$work"
    python3 "$HERE/trial.py" check-inputs --inputs "$work/inputs" --copy "$work/workspace/inputs"
    mkdir "$work/started" || die "$work has already been started"
    mkdir -p "$work/out/submit" "$work/reports"
    settings=(--env "TRIAL_UPSTREAM=$upstream")
    extra=()
    launcher=(bash -c 'mkdir -p "$CARGO_HOME" && cp /opt/cargo-config.toml "$CARGO_HOME/config.toml" && exec sleep "$0"' "$limit")
    if [[ "$agent" == yes ]]; then
        mkdir "$work/harness"
        settings+=(--env "TRIAL_PROXY=$proxy" --env "TRIAL_LIMIT=$limit")
        settings+=(--env "TRIAL_MODEL=${model:-$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["model"])' "$HERE/agent.json")}")
        extra=(--volume "$work/harness:/harness")
        launcher=(bash -c 'exec /opt/agent/agent.sh')
    fi
    docker run --detach --name "$name" \
        --network "$network" --cap-drop ALL --security-opt no-new-privileges --read-only \
        --tmpfs /tmp:exec,size="${TRIAL_TMPFS:-8g}" --pids-limit 512 \
        --user "$(id -u):$(id -g)" --cpus "${TRIAL_CPUS:-2}" --memory "${TRIAL_MEMORY:-8g}" \
        --env HOME=/tmp/home --env TMPDIR=/tmp --env CARGO_HOME=/tmp/home/cargo --env CARGO_BUILD_JOBS=2 \
        "${settings[@]}" --workdir /work \
        --volume "$work/workspace:/work" --volume "$work/out:/out" --volume "$work/reports:/reports:ro" \
        ${extra[@]+"${extra[@]}"} \
        "$image" "${launcher[@]}"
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
    key=''
    while (($#)); do
        case "$1" in
            --name) name="$2" ;;
            --work) work="$2" ;;
            --key-file) key="$2" ;;
            *) die "unexpected argument $1" ;;
        esac
        shift 2
    done
    [[ -n "$name" && -n "$work" ]] || die "probe needs --name and --work"
    docker exec "$name" python3 -c '
import json, os, socket, urllib.error, urllib.request
direct = {}
hosts = ["1.1.1.1", "github.com", "static.crates.io", "pypi.org"]
if os.environ.get("TRIAL_UPSTREAM"):
    hosts.append(os.environ["TRIAL_UPSTREAM"].split("//")[-1])
for host in hosts:
    try:
        socket.create_connection((host, 443), timeout=5).close()
        direct[host] = "reachable"
    except OSError as error:
        direct[host] = "unreachable: " + type(error).__name__
through = None
if os.environ.get("TRIAL_PROXY"):
    through = {}
    try:
        with urllib.request.urlopen(os.environ["TRIAL_PROXY"] + "/models", timeout=60) as response:
            listed = [m.get("id") for m in json.load(response).get("data", [])]
            through = {"status": response.status, "model_listed": os.environ["TRIAL_MODEL"].split("/")[-1] in listed}
    except urllib.error.HTTPError as error:
        through = {"status": error.code}
    except OSError as error:
        through = {"status": "unreachable: " + type(error).__name__}
print(json.dumps({"direct": direct, "through_the_proxy": through, "environment": sorted(os.environ)}, indent=2))
' | python3 -c '
import json, subprocess, sys
found = json.load(sys.stdin)
agent = subprocess.run(["docker", "inspect", "--format", "{{range .Mounts}}{{.Source}} {{.Destination}}{{println}}{{end}}", sys.argv[1]],
                       capture_output=True, text=True, check=True).stdout
mounts = dict(line.split() for line in agent.splitlines() if line.strip())
found["mounts"] = sorted(mounts.values())
found["key_file_mounted"] = (sys.argv[2] in mounts) if len(sys.argv) > 2 else None
print(json.dumps(found, indent=2))
' "$name" ${key:+"$(readlink -f "$key")"} | tee "$work/probe.json"
    ;;
exec)
    [[ "${1:-}" == --name && -n "${2:-}" && "${3:-}" == -- ]] || die "exec needs --name NAME -- CMD..."
    name="$2"
    shift 3
    docker exec --workdir /work "$name" "$@"
    ;;
stop)
    cap_label="$(docker inspect --format '{{if .State.Running}}{{index .Config.Labels "trial.credit-cap"}}{{else}}stopped{{end}}' "$1-proxy" 2>/dev/null)" || cap_label=stopped
    # Close admission first: the supervisor records why the run stopped as soon
    # as it sees the client gone. A failure here must not keep the client running.
    if [[ "$cap_label" =~ ^[0-9]+$ ]]; then
        docker exec "$1-proxy" python3 -B /opt/agent/budget.py /run/proxy/meter --close \
            || echo "container.sh: could not close the proxy's admission before the stop" >&2
    fi
    docker stop --time 10 "$1"
    [[ "$cap_label" != stopped ]] || exit 0
    if [[ "$cap_label" =~ ^[0-9]+$ ]]; then
        docker exec "$1-proxy" python3 -B /opt/agent/budget.py /run/proxy/meter --drain
    fi
    docker stop --time 10 "$1-proxy" >/dev/null
    ;;
*)
    die "unknown command $cmd"
    ;;
esac
