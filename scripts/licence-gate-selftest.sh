#!/usr/bin/env bash
set -euo pipefail

readonly SELFTEST=licence-gate-selftest
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly GATE="$HERE/licence-gate.sh"
SELFTEST_PATH="$HERE/$(basename "${BASH_SOURCE[0]}")"
readonly SELFTEST_PATH

usage() {
    cat <<'EOF'
usage: scripts/licence-gate-selftest.sh

Exercises scripts/licence-gate.sh against disposable repositories built under
a temporary directory at run time. Nothing in this checkout is written and no
copyleft notice is ever tracked here: each case commits a change in a clone of
a small clean fixture, runs the gate on that diff, and checks the exit status
(0 clean, 1 rejected, 2 usage error) plus, for a rejection, that the report
names the offending path or notice.

Needs bash, git, awk and grep. No network access.

Exit status: 0 every case behaved as expected, 1 at least one case failed,
2 the self-test could not run.
EOF
}

for argument in "$@"; do
    case $argument in
        -h | --help) usage; exit 0 ;;
        *)
            usage >&2
            printf '%s: error: unknown argument: %s\n' "$SELFTEST" "$argument" >&2
            exit 2
            ;;
    esac
done

if [[ ! -x $GATE ]]; then
    printf '%s: error: %s is missing or not executable\n' "$SELFTEST" "$GATE" >&2
    exit 2
fi
for tool in git awk grep; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf '%s: error: %s is not on PATH\n' "$SELFTEST" "$tool" >&2
        exit 2
    fi
done

WORK="$(mktemp -d "${TMPDIR:-/tmp}/licence-gate-selftest.XXXXXX")" || exit 2
trap 'rm -rf "$WORK"' EXIT

passed=0
failed=0
REPO=''

pass() {
    passed=$((passed + 1))
    printf 'ok    %s\n' "$1"
}

fail() {
    failed=$((failed + 1))
    printf 'FAIL  %s\n' "$1" >&2
    if [[ -n ${2:-} ]]; then
        printf '%s\n' "$2" | sed 's/^/        | /' >&2
    fi
}

check() {
    local label=$1 want=$2 rc=0 out line
    shift 2
    local -a must=() must_not=()
    while [[ ${1:-} != -- ]]; do
        if [[ $1 == --without ]]; then
            must_not+=("$2")
            shift 2
        else
            must+=("$1")
            shift
        fi
    done
    shift
    out="$(cd "$REPO" && "$GATE" "$@" 2>&1)" || rc=$?
    if ((rc != want)); then
        fail "$label: want exit $want, got $rc" "$out"
        return
    fi
    for line in ${must[@]+"${must[@]}"}; do
        if ! grep -qF -- "$line" <<<"$out"; then
            fail "$label: output lacks '$line'" "$out"
            return
        fi
    done
    for line in ${must_not[@]+"${must_not[@]}"}; do
        if grep -qF -- "$line" <<<"$out"; then
            fail "$label: output must not contain '$line'" "$out"
            return
        fi
    done
    pass "$label"
}

cg() {
    git -C "$REPO" -c user.name=selftest -c user.email=selftest@example.invalid \
        -c commit.gpgsign=false -c core.hooksPath=/dev/null -c advice.detachedHead=false "$@"
}

case_repo() {
    REPO="$WORK/$1"
    git clone -q -c core.hooksPath=/dev/null "$BASE" "$REPO"
    cg checkout -q -b feature
}

put() {
    mkdir -p "$REPO/$(dirname "$1")"
    cat >"$REPO/$1"
}

commit() {
    cg add -A
    cg commit -qm "$1"
}

write_spec() {
    put "${1:-docs/specs/dme-cts.md}" <<'EOF'
Source:    OpenROAD (https://github.com/The-OpenROAD-Project/OpenROAD)
Revision:  9b5c89e
Licence:   GPL-3.0
Read on:   2026-12-20
Scope:     DME clock-tree topology

Behaviour in prose and mathematics only; no code excerpts.
EOF
}

BASE="$WORK/base"
git init -q -b main "$BASE"
mkdir -p "$BASE/ariadne-pnr/src" "$BASE/docs/specs" "$BASE/scripts"
cat >"$BASE/Cargo.toml" <<'EOF'
[workspace]
resolver = "2"
members = ["ariadne-pnr"]
EOF
cat >"$BASE/ariadne-pnr/Cargo.toml" <<'EOF'
[package]
name = "ariadne-pnr"
version = "0.0.0"
license = "MIT"
edition = "2021"
EOF
printf '%s\n' '//! Seed crate, MIT.' 'pub fn seed() {}' >"$BASE/ariadne-pnr/src/lib.rs"
cat >"$BASE/CONTRIBUTING.md" <<'EOF'
# Contributing

| Source | Licence | Rule |
|---|---|---|
| Any GPL/LGPL/AGPL placement, routing, or geometry codebase | GPL / LGPL / AGPL | Run as external black-box programs only |

## The spec route for copyleft sources

The reading session writes only the spec. Its PR touches `docs/specs/` and
`docs/sources.md` only: zero Rust code, tests, or fixtures.
EOF
printf '%s\n' '# Specifications' '' 'A specification starts with a header:' '' '    Licence:   <licence of the source>' >"$BASE/docs/specs/README.md"
printf '%s\n' '# ariadne-pnr' '' 'MIT. See LICENSE.' >"$BASE/README.md"
printf '%s\n' '#!/usr/bin/env bash' 'echo benchmark' >"$BASE/scripts/bench.sh"
REPO="$BASE"
commit fixture

echo '# notices: allowed'

case_repo clean-change
put ariadne-pnr/src/legalize.rs <<'EOF'
//! Row snapping and keepout enforcement, written from the Abacus paper.
pub fn legalize() {}
EOF
printf '%s\n' 'pub fn hpwl() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
put ariadne-pnr/src/notice_free.rs <<'EOF'
// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Two AM Logic, Inc
// Copyright (c) 2026 Free Software Foundation, Inc.
//! The original is GPL-licensed and was not consulted.
EOF
put Cargo.lock <<'EOF'
# This file is automatically @generated by Cargo.
version = 4
EOF
commit 'implementation change with permissive notices'
check 'a normal implementation change with no prohibited notice passes' 0 'PASS' 'notices: ok (4 file(s) scanned)' -- --base main

case_repo deleted-notice
put ariadne-pnr/src/legacy.rs <<'EOF'
// SPDX-License-Identifier: GPL-2.0
pub fn legacy() {}
EOF
commit 'add a notice'
notice_sha="$(cg rev-parse HEAD)"
put ariadne-pnr/src/legacy.rs <<'EOF'
pub fn legacy() {}
EOF
commit 'remove the notice'
check 'removing a notice is not an addition' 0 'PASS' -- --base "$notice_sha"

case_repo prose
put docs/oracles.md <<'EOF'
# External oracles

OpenROAD is distributed under GPLv3 and is run as a black box. Its licence is
the GNU General Public License; no source was read.
EOF
printf '%s\n' '' 'Differential checks against AGPL-3.0 tools.' >>"$REPO/README.md"
commit 'document the oracles'
check 'Markdown prose may name a copyleft licence' 0 'PASS' 'notices: ok (0 file(s) scanned)' -- --base main

case_repo tooling
put .loom/scripts/tool.sh <<'EOF'
#!/usr/bin/env bash
# pre-GPLv3 3.2.57; see https://www.gnu.org/licenses/
EOF
put .agents/skills/repo/setup.sh <<'EOF'
#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0
EOF
put .claude/skills/repo/SKILL.md <<'EOF'
# Skill
GNU General Public License
EOF
commit 'resync installed tooling'
check 'installed orchestration trees are not scanned' 0 'PASS' 'notices: ok (0 file(s) scanned)' -- --base main

case_repo gate-itself
cp "$GATE" "$REPO/scripts/licence-gate.sh"
cp "$SELFTEST_PATH" "$REPO/scripts/licence-gate-selftest.sh"
commit 'add the gate'
check "the gate's own scripts are not scanned" 0 'PASS' 'notices: ok (0 file(s) scanned)' -- --base main

case_repo binary
mkdir -p "$REPO/ariadne-pnr/tests/fixtures"
printf 'BEGIN\0\0GPL-3.0\0\0END\0' >"$REPO/ariadne-pnr/tests/fixtures/blob.bin"
commit 'add a binary fixture'
check 'a binary file carries no added lines' 0 'PASS' 'notices: ok (1 file(s) scanned)' -- --base main

case_repo spec-provenance
write_spec
put docs/sources.md <<'EOF'
# Sources read under the spec route

| Project | Revision | Licence | Specification |
|---|---|---|---|
| OpenROAD | 9b5c89e | GPL-3.0 | docs/specs/dme-cts.md |
EOF
put docs/specs/topology.tex <<'EOF'
% Licence: GPL-3.0
EOF
commit 'record the licence of a source read under the spec route'
check 'spec provenance may record the copyleft licence of its source' 0 'PASS' 'notices: ok (0 file(s) scanned)' -- --base main

echo '# notices: rejected'

notice_no=0
while IFS=$'\t' read -r label text; do
    notice_no=$((notice_no + 1))
    case_repo "notice-$notice_no"
    printf '%s\n' "$text" >"$REPO/ariadne-pnr/src/planted.rs"
    commit "plant a notice: $label"
    check "$label is rejected" 1 'FAIL' 'notices: REJECTED' 'ariadne-pnr/src/planted.rs:1:' -- --base main
done <<'EOF'
an SPDX GPL declaration	SPDX-License-Identifier: GPL-3.0-only
an SPDX LGPL declaration	SPDX-License-Identifier: LGPL-2.1-or-later
an SPDX declaration dual-licensed with a permissive licence	SPDX-License-Identifier: GPL-2.0-only OR BSD-3-Clause
an SPDX AGPL declaration	SPDX-License-Identifier: AGPL-3.0
a versioned GPL identifier in prose	Licensed under GPLv2.
a versioned GPL identifier with a hyphen	Licensed under GPL-3.0.
a bare versioned identifier with no licence word	see GPL2 for the terms
a spelled-out GNU General Public License	Licensed under the GNU General Public License, version 3.
a spelled-out GNU Lesser General Public License	Licensed under the GNU Lesser General Public License.
a spelled-out GNU Affero General Public License	Licensed under the GNU Affero General Public License.
a GNU Public License without the word General	Licensed under the GNU Public License.
the FSF notice sentence	This program is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation.
the FSF later-version clause	either version 2 of the License, or (at your option) any later version.
the FSF licence URL	You should have received a copy of the GNU General Public License along with this program; if not, see <https://www.gnu.org/licenses/>.
the tail of a pasted licence	END OF TERMS AND CONDITIONS
a pasted licence heading	TERMS AND CONDITIONS FOR COPYING, DISTRIBUTION AND MODIFICATION
an unversioned GPL licence field	// License: GPL
an unversioned LGPL declaration	// This file is licensed under the LGPL.
an unversioned AGPL release declaration	// Released under the AGPL.
an unversioned GPL licence assignment	license = "GPL"
an unversioned GPL distribution declaration	// Distributed under GPL.
an unversioned GPL terms declaration	// Licensed under the terms of the GPL.
a dual licence declaration with an unversioned acronym	// Licence: (MIT OR LGPL)
a quoted licence field with an unversioned acronym	"license": "AGPL"
a lowercase licence name	licensed under the gnu lesser general public license
an all-caps licence name	GNU GENERAL PUBLIC LICENSE
EOF

case_repo notice-lowercase-spdx
put ariadne-pnr/src/planted.rs <<'EOF'
// spdx-license-identifier: gpl-3.0
pub fn planted() {}
EOF
commit 'plant a lowercase SPDX line'
check 'a lowercase SPDX declaration is rejected' 1 'FAIL' 'ariadne-pnr/src/planted.rs:1:' -- --base main

case_repo notice-fixture
put ariadne-pnr/tests/fixtures/cell.lef <<'EOF'
# Licence: GPL-3.0
MACRO INV
END INV
EOF
commit 'add a fixture carrying a notice'
check 'a notice in a test fixture is rejected' 1 'FAIL' 'ariadne-pnr/tests/fixtures/cell.lef:1:' -- --base main

case_repo notice-markdown-fixture
put tests/fixtures/upstream.md <<'EOF'
<!-- SPDX-License-Identifier: GPL-3.0-only -->
EOF
put ariadne-pnr/tests/fixtures/nested.md <<'EOF'
<!-- License: LGPL -->
EOF
put ariadne-pnr/src/embedded.md <<'EOF'
<!-- License: AGPL -->
EOF
put docs/fixtures/sample.md <<'EOF'
<!-- License: GPL -->
EOF
commit 'add Markdown implementation inputs'
check 'Markdown implementation inputs are scanned' 1 'FAIL' 'tests/fixtures/upstream.md:1:' 'ariadne-pnr/tests/fixtures/nested.md:1:' 'ariadne-pnr/src/embedded.md:1:' 'docs/fixtures/sample.md:1:' -- --base main

case_repo notice-hunk-plus
put ariadne-pnr/src/count.cpp <<'EOF'
int count = 0;
void update() {
    count++;
}
EOF
commit 'seed source'
source_base="$(cg rev-parse HEAD)"
put ariadne-pnr/src/count.cpp <<'EOF'
int count = 0;
void update() {
++count; // SPDX-License-Identifier: GPL-3.0-only
// License: AGPL
    count++;
}
EOF
commit 'add notices inside a hunk'
check 'added lines starting with two plus signs and their successors are scanned' 1 'FAIL' 'ariadne-pnr/src/count.cpp:3:' 'ariadne-pnr/src/count.cpp:4:' -- --base "$source_base"

case_repo notice-script
printf '%s\n' '# GNU General Public License' 'print("bench")' >"$REPO/scripts/bench.py"
commit 'add a script carrying a notice'
check 'a notice in a script outside the gate is rejected' 1 'FAIL' 'scripts/bench.py:1:' -- --base main

case_repo notice-plain-doc
printf '%s\n' 'GNU General Public License' >"$REPO/docs/copying.txt"
commit 'add a plain-text licence copy'
check 'a notice in documentation that is not Markdown is rejected' 1 'FAIL' 'docs/copying.txt:1:' -- --base main

case_repo notice-workflow
put .github/workflows/x.yml <<'EOF'
name: x
# GNU Lesser General Public License
EOF
commit 'add a workflow carrying a notice'
check 'a notice in a workflow file is rejected' 1 'FAIL' '.github/workflows/x.yml:2:' -- --base main

case_repo notice-line-number
printf '%s\n' 'pub fn a() {}' 'pub fn b() {}' 'pub fn d() {}' 'pub fn e() {}' >"$REPO/ariadne-pnr/src/lib.rs"
commit 'extend the crate root'
printf '%s\n' '' '// SPDX-License-Identifier: GPL-3.0-only' 'pub fn c() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'add a notice below existing code'
check 'the notice line number counts from the start of the new file' 1 'FAIL' 'ariadne-pnr/src/lib.rs:6:' -- --base main

case_repo notice-lookalike-identifier
put ariadne-pnr/src/planted.rs <<'EOF'
pub const WIRE2GPL3: u32 = 3;
pub const REGPL2_MODE: bool = false;
pub fn gplish(x: f64) -> f64 {
    x
}
EOF
commit 'add identifiers that merely contain the letters gpl'
check 'an identifier that embeds gpl and a digit is not a notice' 0 'PASS' -- --base main

case_repo notice-quoted-path
put "ariadne-pnr/src/ports \"delay\".rs" <<'EOF'
// SPDX-License-Identifier: GPL-3.0-only
EOF
commit 'add a quoted path carrying a notice'
check 'a notice in a path that git quotes is rejected' 1 'FAIL' 'ports "delay".rs:1:' -- --base main

echo '# spec-route: allowed'

case_repo spec-only
write_spec
put docs/sources.md <<'EOF'
# Sources read under the spec route

| Project | Revision | Licence | Specification |
|---|---|---|---|
| OpenROAD | 9b5c89e | GPL-3.0 | docs/specs/dme-cts.md |
EOF
cat >>"$REPO/docs/specs/README.md" <<'EOF'

## Index

- `dme-cts.md`
EOF
commit 'spec route'
check 'a spec-only diff including docs/sources.md passes' 0 'PASS' 'spec-route: ok (spec-route change: 3 path(s)' -- --base main

case_repo spec-only-nested
write_spec docs/specs/cts/dme/topology.md
commit 'nested spec'
check 'a spec in a nested directory under docs/specs/ passes alone' 0 'PASS' 'spec-route: ok (spec-route change: 1 path(s)' -- --base main

case_repo spec-deleted
cg rm -q docs/specs/README.md
commit 'remove a spec'
check 'deleting a spec changes nothing outside docs/specs/' 0 'PASS' 'spec-route: ok (spec-route change: 1 path(s)' -- --base main

case_repo sources-only
put docs/sources.md <<'EOF'
# Sources read under the spec route

| Project | Revision | Licence | Specification |
|---|---|---|---|
| OpenROAD | 9b5c89e | GPL-3.0 | none yet |
EOF
commit 'source register only'
check 'docs/sources.md alone passes' 0 'PASS' 'spec-route: ok (spec-route change: 1 path(s)' -- --base main

case_repo code-only
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'implementation only'
check 'an implementation-only diff passes' 0 'PASS' 'spec-route: ok (ordinary change: 1 path(s)' -- --base main

case_repo docs-outside
put docs/oracles.md <<'EOF'
# External oracles
EOF
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
put docs/specs-notes.md <<'EOF'
Notes that are not a specification.
EOF
commit 'docs outside the spec route'
check 'docs outside the spec route do not turn a diff into a spec-route change' 0 'PASS' 'spec-route: ok (ordinary change: 3 path(s)' -- --base main

case_repo empty
check 'an empty diff passes' 0 'PASS' 'spec-route: ok (no changes)' 'notices: ok (0 file(s) scanned)' -- --base main

echo '# spec-route: rejected'

case_repo spec-plus-rust
write_spec
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'spec plus Rust'
check 'a mixed spec and Rust diff is rejected' 1 'FAIL' 'spec-route: REJECTED' '1 path(s) outside docs/specs/ and docs/sources.md' 'M ariadne-pnr/src/lib.rs' --without 'spec-route: ok' -- --base main

case_repo spec-plus-fixture
write_spec
put ariadne-pnr/tests/fixtures/nangate45.lef <<'EOF'
MACRO INVX1
END INVX1
EOF
commit 'spec plus fixture'
check 'a spec with a test fixture is rejected' 1 'FAIL' 'spec-route: REJECTED' 'A ariadne-pnr/tests/fixtures/nangate45.lef' -- --base main

case_repo spec-plus-readme
write_spec
printf '%s\n' 'Edit.' >>"$REPO/README.md"
commit 'spec plus README'
check 'a spec with an unrelated document is rejected' 1 'FAIL' 'spec-route: REJECTED' 'M README.md' -- --base main

case_repo spec-plus-sources-with-code
write_spec
put docs/sources.md <<'EOF'
# Sources read under the spec route
EOF
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
put .github/workflows/ci.yml <<'EOF'
# CI
EOF
commit 'spec, sources and code'
check 'both spec-route paths are listed as allowed and every other path as outside' 1 'FAIL' 'spec-route: REJECTED: 2 path(s) outside' 'changes 2 path(s) under them' 'spec-route path: A docs/specs/dme-cts.md' 'spec-route path: A docs/sources.md' 'outside: M ariadne-pnr/src/lib.rs' 'outside: A .github/workflows/ci.yml' -- --base main

case_repo sources-plus-code
put docs/sources.md <<'EOF'
# Sources read under the spec route
EOF
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'sources register plus code'
check 'docs/sources.md with code is rejected' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' -- --base main

case_repo spec-deleted-plus-code
cg rm -q docs/specs/README.md
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'delete a spec beside code'
check 'a deleted spec path still triggers the isolation rule' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' -- --base main

case_repo spec-renamed-out
cg mv docs/specs/README.md docs/notes.md
commit 'move a spec out of docs/specs/'
check 'both sides of a rename count as changed paths' 1 'FAIL' 'spec-route: REJECTED' 'A docs/notes.md' -- --base main

case_repo spec-lookalike
write_spec
put docs/sources.md.bak <<'EOF'
stale copy
EOF
commit 'spec plus a lookalike of docs/sources.md'
check 'a path that merely starts like docs/sources.md is outside the spec route' 1 'FAIL' 'spec-route: REJECTED' 'A docs/sources.md.bak' -- --base main

case_repo spec-unicode-path
write_spec 'docs/specs/délai.md'
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'spec with a non-ASCII name plus code'
check 'a non-ASCII spec path plus code is rejected' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' -- --base main

case_repo spec-space-path
write_spec 'docs/specs/dme cts.md'
commit 'spec with a space in its name'
check 'a spec path with a space passes alone' 0 'PASS' 'spec-route: ok (spec-route change: 1 path(s)' -- --base main

case_repo report-bound
write_spec
i=0
while ((i < 30)); do
    printf '%s\n' 'pub fn unit() {}' >"$REPO/ariadne-pnr/src/unit_$i.rs"
    i=$((i + 1))
done
commit 'spec with thirty implementation files'
out="$(cd "$REPO" && "$GATE" --base main 2>&1)" && rc=0 || rc=$?
reported="$(printf '%s\n' "$out" | grep -c "spec-route:   outside: [AM] " || true)"
if [[ $rc -eq 1 && $reported -eq 20 ]] && grep -qF 'outside: ... and 10 more' <<<"$out"; then
    pass 'the outside-path report is bounded'
else
    fail "the outside-path report is bounded: exit $rc, $reported path lines" "$out"
fi

echo '# diff range'

case_repo base-moved-code
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'code on the feature branch'
cg checkout -q main
write_spec
commit 'a spec lands on the base branch'
cg checkout -q feature
check 'a moved base does not turn an implementation change into a mixed one' 0 'PASS' 'spec-route: ok (ordinary change: 1 path(s)' --without 'docs/specs/dme-cts.md' -- --base main

case_repo base-moved-spec
write_spec
commit 'a spec on the feature branch'
cg checkout -q main
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'code lands on the base branch'
cg checkout -q feature
check 'a moved base does not turn a spec-route change into a mixed one' 0 'PASS' 'spec-route: ok (spec-route change: 1 path(s)' --without 'ariadne-pnr/src/lib.rs' -- --base main

case_repo test-merge
write_spec
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'spec plus Rust'
cg checkout -q -b ci-merge main
cg merge --no-ff -q feature
check 'an explicit head is diffed even when the checkout is a test merge' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' -- --base main --head feature

case_repo shas
write_spec
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'spec plus Rust'
head_sha="$(cg rev-parse HEAD)"
base_sha="$(cg rev-parse main)"
cg checkout -q main
check 'base and head may be commit ids' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' -- --base "$base_sha" --head "$head_sha"

echo '# batched changes'

case_repo batch-clean
write_spec
commit 'spec-only PR'
cg checkout -q main
cg merge --no-ff -qm 'merge spec PR' feature
cg checkout -q -b implementation origin/main
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'code-only PR'
cg checkout -q main
cg merge --no-ff -qm 'merge code PR' implementation
check 'a batch containing valid spec-only and code-only PRs passes' 0 'PASS' -- --batch --base origin/main --head main
check 'the same tree as a single PR is rejected' 1 'spec-route: REJECTED' -- --base origin/main --head main

case_repo batch-mixed
write_spec
commit 'spec commit in mixed PR'
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'code commit in mixed PR'
cg checkout -q main
cg merge --no-ff -qm 'merge mixed PR' feature
check 'a batch containing one mixed multi-commit PR is rejected' 1 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' -- --batch --base origin/main --head main
check 'a linear mixed change is rejected as one unit' 1 'spec-route: REJECTED' -- --batch --base origin/main --head feature
check 'a batch base off the first-parent chain is rejected' 2 'first-parent' -- --batch --base feature --head main

case_repo batch-notices
write_spec
commit 'spec-only PR'
cg checkout -q main
cg merge --no-ff -qm 'merge spec PR' feature
cg checkout -q -b implementation origin/main
put ariadne-pnr/src/upstream.rs <<'EOF'
// License: GPL
EOF
commit 'code-only PR with a notice'
cg checkout -q main
cg merge --no-ff -qm 'merge code PR' implementation
check 'a batch still scans combined implementation additions for notices' 1 'notices: REJECTED' 'ariadne-pnr/src/upstream.rs:1:' --without 'spec-route: REJECTED' -- --batch --base origin/main --head main
echo '# default base and arguments'

case_repo default-base
write_spec
printf '%s\n' 'pub fn cts() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'spec plus Rust'
check 'without --base the clone default branch is the base' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' --
cg symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/missing
check 'without a usable origin/HEAD, origin/<default> is the base' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' --
cg update-ref -d refs/remotes/origin/HEAD
cg update-ref -d refs/remotes/origin/main
check 'without remotes, main is the base' 1 'FAIL' 'spec-route: REJECTED' 'M ariadne-pnr/src/lib.rs' --
cg branch -q -m main trunk
if out="$(cd "$REPO" && "$GATE" 2>&1)"; then
    fail 'without any default branch the gate reports a usage error' "$out"
elif [[ $out == *'cannot find the default branch'* ]]; then
    pass 'without any default branch the gate reports a usage error'
else
    fail 'without any default branch the gate reports a usage error' "$out"
fi

case_repo arguments
printf '%s\n' 'pub fn route() {}' >>"$REPO/ariadne-pnr/src/lib.rs"
commit 'implementation only'
check '--head without --base is a usage error' 2 '--head needs --base' -- --head feature
check 'an unknown base revision is a usage error' 2 'cannot resolve base revision: no-such-rev' -- --base no-such-rev
check 'an unknown head revision is a usage error' 2 'cannot resolve head revision: no-such-rev' -- --base main --head no-such-rev
check 'an empty --base is a usage error' 2 '--base needs a revision' -- --base ''
check 'an unknown argument is a usage error' 2 'unknown argument: --force' -- --force
check '--help describes the gate' 0 'usage: scripts/licence-gate.sh' -- --help

cg checkout -q --orphan unrelated
commit 'orphan root'
check 'a base with no common ancestor is a usage error' 2 'no common ancestor' -- --base main

if out="$(cd "$WORK" && "$GATE" --base main 2>&1)"; then
    fail 'outside a repository the gate reports a usage error' "$out"
elif [[ $out == *'not inside a git work tree'* ]]; then
    pass 'outside a repository the gate reports a usage error'
else
    fail 'outside a repository the gate reports a usage error' "$out"
fi

printf '%d passed, %d failed\n' "$passed" "$failed"
if ((failed > 0)); then
    exit 1
fi
