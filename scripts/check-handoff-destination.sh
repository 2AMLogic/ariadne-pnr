#!/usr/bin/env bash
# Check the handoff path without opening the note. Exit 2 allows an ignore-rule
# repair. Exit 3 blocks the handoff until the destination can be verified.
set -u

block() {
    printf 'handoff preflight: %s\n' "$1" >&2
    exit 3
}

root=$(git rev-parse --show-toplevel) || block "Run the check inside a Git checkout."
CDPATH='' cd -- "$root" || block "The Git checkout is inaccessible."
directory=.claude
note=$directory/handoff.md

tracked=$(git ls-files -- "$note") || block "Git could not check the index for $note."
if [[ -n "$tracked" ]]; then
    block "$note is tracked in Git. Preserve any note you need and resolve its index entry before retrying."
fi

if [[ -L "$directory" || ( -e "$directory" && ! -d "$directory" ) ]]; then
    block "$directory must be a real directory. Move or replace the existing path before retrying."
fi
parent=$directory
if [[ ! -d "$directory" ]]; then
    parent=.
fi
if [[ ! -w "$parent" || ! -x "$parent" ]]; then
    block "$parent must be writable and searchable to save the note. Check its permissions."
fi

if [[ -L "$note" || ( -e "$note" && ! -f "$note" ) ]]; then
    block "$note must be a regular file. Move or remove the existing path before retrying."
fi
if [[ -f "$note" ]]; then
    single_link=$(find "$note" -prune -type f -links 1 -print) ||
        block "Could not check the link count of $note."
    if [[ -z "$single_link" ]]; then
        block "$note must be a regular file with one link. Move or remove the existing path before retrying."
    fi
    if [[ ! -r "$note" || ! -w "$note" ]]; then
        block "$note must be readable and writable. Check its permissions."
    fi
fi

git check-ignore -q -- "$note"
case $? in
    0) exit 0 ;;
    1)
        printf 'handoff preflight: %s is not ignored. Add /%s to the root .gitignore.\n' "$note" "$note" >&2
        exit 2
        ;;
    *) block "Git could not check the ignore rules for $note." ;;
esac
