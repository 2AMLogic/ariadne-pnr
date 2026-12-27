# `/repo:handoff` — Antigravity CLI and Codex CLI

## Antigravity preflight (step 0)

For `ANTIGRAVITY_AGENT=1`. The reader of the note is
the `"repo-skills-handoff"` entry in `.agents/hooks.json`. Verify that the file
contains one JSON object, that the entry and its `SessionStart` hook are
enabled, and that the command reaches the handoff hook from `.agents/`.
Run from the repository root. The first check verifies the handoff
destination. Copy installs then check the bridge and its sibling handoff
script. Linked installs use the recorded channel's dispatcher to verify
the bridge, handoff script, and minimum version.

```bash
(
  bash scripts/check-handoff-destination.sh || {
    if [ "$?" -eq 2 ]; then exit 2; fi
    exit 3
  }
  # Select enabled entries explicitly because jq's // treats false as absent.
  AGY_CMDS="$(jq -sre '
    select(length == 1 and (.[0] | type == "object"))
    | .[0]["repo-skills-handoff"] as $e
    | select(($e | type) == "object" and $e.enabled != false)
    | ($e.SessionStart // [])[]?
    | select(.enabled != false and (has("type") == false or .type == "command"))
    | .command | strings' .agents/hooks.json)" || exit 1
  AGY_DISPATCH=""
  if [ -f .repo/install-metadata.json ]; then
    AGY_DISPATCH="$(jq -sr '
      if length == 1 and (.[0] | type == "object") then .[0]
      else error("install metadata must contain one JSON object") end
      | select(.mode == "linked")
      | .link_root + "/repo/" + .channel + "/hooks/dispatch.sh"
    ' .repo/install-metadata.json)" || exit 1
  fi
  if [ -n "$AGY_DISPATCH" ]; then
    AGY_QUOTED="$(jq -nr --arg p "$AGY_DISPATCH" '$p | @sh')" || exit 1
    # Match the installed dispatcher invocation without evaluating hook commands.
    AGY_PREFIX="d=$AGY_QUOTED"'; if [ -x "$d" ]; then "$d" agy:SessionStart && exit 0; fi; '
    while IFS= read -r c; do
      case "$c" in
        "$AGY_PREFIX"*)
          (cd .agents && "$AGY_DISPATCH" agy:SessionStart --check </dev/null) && exit 0
          ;;
      esac
    done <<<"$AGY_CMDS"
  else
    # The copy-installed reader needs Python 3; without it startup is silent.
    if ! python3 -I -c 'import itertools, json, os, stat, sys, time' >/dev/null 2>&1; then
      echo "handoff preflight: python3 is unavailable, so startup will not announce the note. Install Python 3 or add it to PATH." >&2
      exit 1
    fi
    while IFS= read -r c; do
      case "$c" in
        */guard-agy-bridge.sh)
          (cd .agents && test -x "$c" && test -x "${c%/*}/session-start-handoff.sh") && exit 0
          ;;
      esac
    done <<<"$AGY_CMDS"
  fi
  exit 1
)
```

Exit 2 means the usable, untracked destination needs the root `.gitignore`
entry `/.claude/handoff.md`. Add it and rerun the preflight. Under
`--dry-run`, report the repair and leave the file alone. Exit 3 means the
destination check could not establish a safe path. Resolve the diagnostic
before continuing, including with `--force`.

Exit 1 means the destination passed and the reader check failed. If
`python3` is unavailable in a copy install, install it or add it to `PATH`,
then rerun the preflight. If you proceed with `--force`, run
`cat .claude/handoff.md` after relaunching.

If the entry or its command is missing, disabled, or stale, re-run the
installer in the consumer's copy or linked mode with `--no-codex` omitted.
If the installer skipped local hooks because the workspace shares its hook
configuration, make the copy-installed hook scripts trackable and reinstall.
For a missing or outdated linked channel, repair the host payload or
activate a compatible version in the recorded channel.

In copy mode the installer does not restore a missing
`.claude/skills/repo/hooks/session-start-handoff.sh`, because
`.repo/resync-ignore` pins it. Restore this repository's tracked copy with
`git restore --source=HEAD -- .claude/skills/repo/hooks/session-start-handoff.sh`.
Reinstalling still repairs the unpinned bridge and hook wiring. If
`.agents/hooks.json` fails validation, correct it to contain one JSON object.

## Version check (step 3)

```bash
agy --version                    # Antigravity: no upstream check, so latest is unknown
codex --version                  # Codex
npm view @openai/codex version 2>/dev/null   # latest Codex, if npm is available
```

`agy update` applies any available Antigravity upgrade.

## Restart block (step 5)

| Runtime | Quit | Update | Relaunch | Note |
|---|---|---|---|---|
| Antigravity CLI | `Ctrl+D Ctrl+D` or `/exit` | `agy update` | `cd <repo-root> && agy` (`agy -c` resumes) | announced by the `.agents/hooks.json` SessionStart hook |
| Codex CLI | `Ctrl+C` or `/exit` | `npm update -g @openai/codex` | `cd <repo-root> && codex` | not announced: `cat .claude/handoff.md` |
