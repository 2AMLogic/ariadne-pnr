#!/usr/bin/env bash
# The agent of the trial, as its image runs it: one OpenCode run on the brief,
# through the proxy, for the clock of the container. The harness is configured
# here and nowhere the agent can write: no sub-agents and no web tools, every
# other tool allowed, and the proxy as the model's API. The credential is the
# proxy's to add; this container holds a placeholder.
#
#   TRIAL_MODEL    the model, as provider/model
#   TRIAL_PROXY    the model's API, behind the proxy
#   TRIAL_BRIEF    what the agent is asked
#   TRIAL_LIMIT   seconds until the container ends, whatever the agent is doing
set -euo pipefail

export HOME=/tmp/home TMPDIR=/tmp CARGO_HOME=/tmp/home/cargo
export XDG_DATA_HOME=/harness/xdg/data XDG_STATE_HOME=/harness/xdg/state XDG_CACHE_HOME=/harness/xdg/cache
# The harness writes into its configuration directory; what the agent could add
# there does not override OPENCODE_CONFIG_CONTENT, which is applied last.
export OPENCODE_CONFIG_DIR=/harness/config
export TRIAL_MODEL="${TRIAL_MODEL:-zai-coding-plan/glm-5.4}"
export TRIAL_PROXY="${TRIAL_PROXY:-http://model:8080/api/coding/paas/v4}"
readonly BRIEF="${TRIAL_BRIEF:-/work/BRIEF.md}"
readonly LIMIT="${TRIAL_LIMIT:?TRIAL_LIMIT is the seconds the container lasts}"
mkdir -p "$CARGO_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$OPENCODE_CONFIG_DIR"
cp /opt/cargo-config.toml "$CARGO_HOME/config.toml"

export OPENCODE_CONFIG_CONTENT
# The model is declared here from agent.json: the container cannot reach models.dev.
OPENCODE_CONFIG_CONTENT="$(python3 - <<'EOF'
import json, os

model = os.environ["TRIAL_MODEL"]
provider, name = model.split("/", 1)
pin = json.load(open("/opt/agent/agent.json"))
entry = pin["model_entry"] if model == pin["model"] else {"id": name, "name": name, "tool_call": True}
print(json.dumps({
    "$schema": "https://opencode.ai/config.json",
    "model": model,
    "default_agent": "trial",
    "autoupdate": False,
    "share": "disabled",
    "provider": {provider: {"options": {
        "baseURL": os.environ["TRIAL_PROXY"],
        "apiKey": "trial: the proxy adds the credential",
    }, "models": {name: entry}}},
    "agent": {"trial": {
        "description": "The agent of the place-and-route trial",
        "mode": "primary",
        "model": model,
        "permission": {"*": "allow", "task": "deny", "webfetch": "deny", "websearch": "deny"},
        "tools": {"write": True, "edit": True, "read": True, "grep": True, "glob": True,
                  "list": True, "todowrite": True, "bash": True,
                  "task": False, "webfetch": False, "websearch": False},
    }},
}))
EOF
)"

cd /work
/opt/agent/opencode run --pure --agent trial --model "$TRIAL_MODEL" "$(cat "$BRIEF")" </dev/null >/harness/agent.log 2>&1 &
agent=$!
# The clock: short sleeps, so that no process list shows the limit. Whichever
# ends first, the agent or the clock, ends the container.
end=$((SECONDS + LIMIT))
while kill -0 "$agent" 2>/dev/null && ((SECONDS < end)); do sleep 2; done
