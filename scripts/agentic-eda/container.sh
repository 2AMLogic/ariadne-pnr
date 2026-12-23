#!/usr/bin/env bash
# Run one command inside the pinned OpenROAD-flow-scripts image, cut off from
# everything the host knows: no network, no capabilities, a read-only root
# filesystem, and only the directories named on the command line.
#
#   scripts/agentic-eda/container.sh [--ro HOST:GUEST] [--rw HOST:GUEST] -- CMD...
#
# Nothing from the host environment or home directory is passed in, so no
# credential can reach a tool that reads the downloaded layouts.
set -euo pipefail

readonly DEFAULT_IMAGE='openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b'
readonly IMAGE="${AGENTIC_EDA_IMAGE:-$DEFAULT_IMAGE}"

mounts=()
while (($#)); do
    case $1 in
        --ro | --rw)
            if [[ $# -lt 2 || $2 != *:* ]]; then
                echo "container.sh: $1 needs HOST:GUEST" >&2
                exit 2
            fi
            mode=ro
            [[ $1 == --rw ]] && mode=rw
            mounts+=(--volume "$2:$mode")
            shift 2
            ;;
        --)
            shift
            break
            ;;
        *)
            echo "container.sh: unexpected argument $1" >&2
            exit 2
            ;;
    esac
done
if (($# == 0)); then
    echo "container.sh: no command given" >&2
    exit 2
fi

exec docker run --rm \
    --network none \
    --cap-drop ALL \
    --security-opt no-new-privileges \
    --read-only \
    --tmpfs /tmp:exec,size="${AGENTIC_EDA_TMPFS:-16g}" \
    --pids-limit 512 \
    --user "$(id -u):$(id -g)" \
    --cpus "${AGENTIC_EDA_CPUS:-2}" \
    --memory "${AGENTIC_EDA_MEMORY:-32g}" \
    --env HOME=/tmp/home \
    --env TMPDIR=/tmp \
    --workdir /OpenROAD-flow-scripts \
    "${mounts[@]}" \
    "$IMAGE" \
    bash -c 'mkdir -p "$HOME" && exec "$@"' bash "$@"
