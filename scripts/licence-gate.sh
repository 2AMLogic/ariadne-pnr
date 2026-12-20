#!/usr/bin/env bash
set -euo pipefail

readonly PROG=licence-gate
readonly SPEC_DIR='docs/specs'
readonly SOURCES_FILE='docs/sources.md'
readonly MAX_REPORT=20
readonly -a GATE_FILES=(scripts/licence-gate.sh scripts/licence-gate-selftest.sh)
readonly -a TOOL_TREES=(.loom .claude .agents)

MERGE_BASE=''
HEAD_SHA=''
LIST=''

usage() {
    cat <<'EOF'
usage: scripts/licence-gate.sh [--batch] [--base <rev> [--head <rev>]]

Clean-room licence gate (CONTRIBUTING.md, "The one hard rule" and "The spec
route for copyleft sources"), normally applied to one PR diff from the merge
base up to the head. Run it inside the repository.

  --base <rev>  The branch the change is proposed against. Default: the
                repository's default branch.
  --head <rev>  The proposed change. Default: HEAD. Needs --base.
  --batch       For merge-group or main-push events. The base must be on the
                head's first-parent history. Each merge commit represents
                one PR in this merge-commit-only repository. Contiguous
                direct commits are checked together. Notices are scanned
                across the combined diff.

Checks
  spec-route  A diff that changes docs/specs/ or docs/sources.md changes
              nothing else. Every changed path counts: deletions and both
              sides of a rename included.
  notices     Added lines of every other changed file carry no copyleft
              licence notice (GPL, LGPL, AGPL): no licence name, versioned
              identifier, explicit licence declaration, FSF licence URL or
              pasted licence text.

Not scanned for notices: docs/specs/ and docs/sources.md, which record the
licence of a source read under the spec route; Markdown prose at the root,
in documentation directories or in README files (source, test and fixture
directories are scanned even for Markdown);
scripts/licence-gate.sh and scripts/licence-gate-selftest.sh, which hold these
patterns and the synthetic inputs; and the installed orchestration trees
.loom/, .claude/ and .agents/.

Exit status: 0 clean, 1 rejected, 2 usage or environment error.
Self-test: scripts/licence-gate-selftest.sh
EOF
}

die() {
    printf '%s: error: %s\n' "$PROG" "$*" >&2
    exit 2
}

note() {
    printf '%s: %s\n' "$PROG" "$*"
}

report() {
    local prefix=$1 entry count=0
    shift
    for entry in "$@"; do
        count=$((count + 1))
        if ((count > MAX_REPORT)); then
            note "$prefix ... and $(($# - MAX_REPORT)) more"
            break
        fi
        note "$prefix $entry"
    done
}

is_spec_path() {
    case $1 in
        "$SOURCES_FILE" | "$SPEC_DIR"/*) return 0 ;;
    esac
    return 1
}

is_scanned_path() {
    local path=$1 entry
    if is_spec_path "$path"; then
        return 1
    fi
    for entry in "${GATE_FILES[@]}"; do
        if [[ $path == "$entry" ]]; then
            return 1
        fi
    done
    for entry in "${TOOL_TREES[@]}"; do
        if [[ $path == "$entry"/* ]]; then
            return 1
        fi
    done
    if [[ $path == *.md ]]; then
        case "/$path" in
            */src/* | */test/* | */tests/* | */fixture/* | */fixtures/* | */testdata/* | */test-data/*)
                return 0 ;;
            */docs/* | */README.md) return 1 ;;
        esac
        if [[ $path != */* ]]; then
            return 1
        fi
    fi
    return 0
}

default_base() {
    local head_ref='' candidate
    head_ref="$(git symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null || true)"
    head_ref="${head_ref#origin/}"
    for candidate in "origin/$head_ref" origin/main main; do
        if [[ -n ${candidate#origin/} ]] &&
            git rev-parse --verify --quiet --end-of-options "$candidate^{commit}" >/dev/null 2>&1; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    return 1
}

scan_file() {
    local path=$1 out=$2
    git diff --no-ext-diff --no-textconv --no-color --no-renames --unified=0 "$MERGE_BASE" "$HEAD_SHA" -- "$path" |
        awk -v path="$path" '
            function is_notice(text, i) {
                for (i = 1; i <= NP; i++) {
                    if (match(text, P[i])) {
                        return 1
                    }
                }
                return 0
            }
            /^diff --git / {
                in_hunk = 0
                next
            }
            /^@@ / {
                in_hunk = 1
                split($3, hunk, ",")
                sub(/^\+/, "", hunk[1])
                line = hunk[1] + 0
                next
            }
            in_hunk && /^ / {
                line++
                next
            }
            in_hunk && /^\+/ {
                text = substr($0, 2)
                if (is_notice(tolower(text))) {
                    printf "%s:%d:%s\n", path, line, substr(text, 1, 200)
                }
                line++
                next
            }
            BEGIN {
                NP = 0
                P[++NP] = "general public licen[cs]e"
                P[++NP] = "gnu +(affero +|lesser +|library +)?public licen[cs]e"
                P[++NP] = "(affero|lesser|library) +(general +)?public licen[cs]e"
                P[++NP] = "(^|[^a-z0-9_])a?l?gpl([-_ ]?v)?[-_ ]?[0-9]"
                P[++NP] = "spdx-license-identifier:.*a?l?gpl"
                P[++NP] = "(^|[^a-z0-9_])licen[cs]e[\042\047]?[[:space:]]*[:=][[:space:]]*" \
                    "[\042\047(]*(the[[:space:]]+)?([a-z0-9.-]+[[:space:]]+(and|or)[[:space:]]+)*(a|l)?gpl([^a-z0-9_-]|$)"
                P[++NP] = "(^|[^a-z0-9_])(licen[cs]ed|released|distributed)[[:space:]]+under[[:space:]]+" \
                    "(the[[:space:]]+terms[[:space:]]+of[[:space:]]+)?(the[[:space:]]+)?(a|l)?gpl([^a-z0-9_-]|$)"
                P[++NP] = "gnu\\.org/licen[cs]es"
                P[++NP] = "end of terms and conditions"
                P[++NP] = "terms and conditions for copying, distribution and modification"
                P[++NP] = "\\(at your option\\) any later version"
            }
        ' >>"$out"
}

check_spec_route() {
    local base=$1 head=$2 status path
    local -a spec_paths=() outside=()
    git diff --name-status --no-renames --no-ext-diff -z "$base" "$head" >"$LIST" ||
        die 'git diff failed'
    while IFS= read -r -d '' status && IFS= read -r -d '' path; do
        if is_spec_path "$path"; then
            spec_paths+=("$status $path")
        else
            outside+=("$status $path")
        fi
    done <"$LIST"
    if ((${#spec_paths[@]})) && ((${#outside[@]})); then
        note "spec-route: REJECTED: ${#outside[@]} path(s) outside $SPEC_DIR/ and $SOURCES_FILE in a diff that changes ${#spec_paths[@]} path(s) under them"
        report 'spec-route:   spec-route path:' "${spec_paths[@]}"
        report 'spec-route:   outside:' "${outside[@]}"
        note "spec-route: CONTRIBUTING.md, \"The spec route for copyleft sources\": a spec-route PR touches $SPEC_DIR/ and $SOURCES_FILE only, zero code, tests or fixtures"
        return 1
    elif ((${#spec_paths[@]})); then
        note "spec-route: ok (spec-route change: ${#spec_paths[@]} path(s), all under $SPEC_DIR/ or $SOURCES_FILE)"
    elif ((${#outside[@]})); then
        note "spec-route: ok (ordinary change: ${#outside[@]} path(s), none under $SPEC_DIR/ or $SOURCES_FILE)"
    else
        note 'spec-route: ok (no changes)'
    fi
}

check_batch_spec_route() {
    local history commit parent other_parents
    local previous=$MERGE_BASE linear_base=$MERGE_BASE rejected=0
    history="$(git rev-list --first-parent --reverse --parents "$MERGE_BASE..$HEAD_SHA")" ||
        die 'cannot read batch history'
    while read -r commit parent other_parents; do
        [[ -n $commit ]] || continue
        [[ $parent == "$previous" ]] || die 'batch base is not on the first-parent history'
        if [[ -n $other_parents ]]; then
            # Merge commits delimit PRs. Check any preceding run of direct
            # commits as a single change before checking the merged PR.
            if [[ $linear_base != "$parent" ]]; then
                note "spec-route: direct commits $linear_base..$parent"
                check_spec_route "$linear_base" "$parent" || rejected=1
            fi
            note "spec-route: merged change $parent..$commit"
            check_spec_route "$parent" "$commit" || rejected=1
            linear_base=$commit
        fi
        previous=$commit
    done <<<"$history"
    if [[ $linear_base != "$HEAD_SHA" || $MERGE_BASE == "$HEAD_SHA" ]]; then
        note "spec-route: direct commits $linear_base..$HEAD_SHA"
        check_spec_route "$linear_base" "$HEAD_SHA" || rejected=1
    fi
    return "$rejected"
}

main() {
    local base='' head='' base_sha i status path line
    local -a statuses=() paths=() notices=()
    local rejected=0 scanned=0 batch=0
    while (($#)); do
        case $1 in
            --base)
                if [[ $# -lt 2 || -z ${2:-} ]]; then
                    die "$1 needs a revision"
                fi
                base=$2
                shift 2
                ;;
            --head)
                if [[ $# -lt 2 || -z ${2:-} ]]; then
                    die "$1 needs a revision"
                fi
                head=$2
                shift 2
                ;;
            --batch)
                batch=1
                shift
                ;;
            -h | --help)
                usage
                exit 0
                ;;
            *)
                usage >&2
                die "unknown argument: $1"
                ;;
        esac
    done
    if [[ -z $base && -n $head ]]; then
        die '--head needs --base'
    fi
    git rev-parse --is-inside-work-tree >/dev/null 2>&1 || die 'not inside a git work tree'
    cd "$(git rev-parse --show-toplevel)"
    if [[ -z $base ]]; then
        base="$(default_base)" || die 'cannot find the default branch; pass --base <rev>'
    fi
    head=${head:-HEAD}
    base_sha="$(git rev-parse --verify --quiet --end-of-options "$base^{commit}")" ||
        die "cannot resolve base revision: $base"
    HEAD_SHA="$(git rev-parse --verify --quiet --end-of-options "$head^{commit}")" ||
        die "cannot resolve head revision: $head"
    MERGE_BASE="$(git merge-base "$base_sha" "$HEAD_SHA")" ||
        die "no common ancestor between $base and $head"
    if ((batch)) && [[ $base_sha != "$MERGE_BASE" ]]; then
        die 'batch base is not on the first-parent history'
    fi
    note "repository: $(pwd), base $base at $base_sha, merge base $MERGE_BASE, head $head at $HEAD_SHA"

    LIST="$(mktemp)" || die 'cannot create a temporary file'
    trap 'rm -f -- "$LIST" "${LIST}.notices"' EXIT
    if ((batch)); then
        check_batch_spec_route || rejected=1
        git diff --name-status --no-renames --no-ext-diff -z "$MERGE_BASE" "$HEAD_SHA" >"$LIST" ||
            die 'git diff failed'
    else
        check_spec_route "$MERGE_BASE" "$HEAD_SHA" || rejected=1
    fi
    while IFS= read -r -d '' status && IFS= read -r -d '' path; do
        statuses+=("$status")
        paths+=("$path")
    done <"$LIST"

    : >"${LIST}.notices"
    for ((i = 0; i < ${#paths[@]}; i++)); do
        case "${statuses[i]}" in
            A | C | M | T) ;;
            *) continue ;;
        esac
        if ! is_scanned_path "${paths[i]}"; then
            continue
        fi
        scan_file "${paths[i]}" "${LIST}.notices" || die "git diff failed for ${paths[i]}"
        scanned=$((scanned + 1))
    done
    while IFS= read -r line; do
        notices+=("$line")
    done <"${LIST}.notices"

    if ((${#notices[@]})); then
        note "notices: REJECTED: ${#notices[@]} copyleft notice(s) in added implementation content"
        report 'notices:   ' "${notices[@]}"
        note 'notices: CONTRIBUTING.md, "The one hard rule": no code, comments, lookup tables, error messages, or test fixtures are copied or transliterated from another tool'
        rejected=1
    else
        note "notices: ok ($scanned file(s) scanned)"
    fi

    if ((rejected)); then
        note 'FAIL'
        exit 1
    fi
    note 'PASS'
}

main "$@"
