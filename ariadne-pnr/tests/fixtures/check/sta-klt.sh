#!/bin/sh
# A stand-in for a `klt` whose `sta` answers with a recorded report: it answers
# `--version`, and for `sta REQUEST` it keeps a copy of the request as
# `sta-request-seen.json` and prints the file `sta-report.json` kept beside the
# DEF the request names, as the recorded run answered. Without that file it
# fails as a run fails. Anything else, `equiv` included, it refuses.
if [ "$1" = --version ]; then
    echo "klt 0.0 (stand-in)"
    exit 0
fi
if [ "$1" = sta ] && [ -n "$2" ]; then
    def=$(sed -n 's/.*"def": *"\([^"]*\)".*/\1/p' "$2")
    if [ -z "$def" ]; then
        echo "the stand-in klt needs the request to name a def" >&2
        exit 1
    fi
    dir=$(dirname "$def")
    cp "$2" "$dir/sta-request-seen.json"
    if [ -f "$dir/sta-report.json" ]; then
        exec cat "$dir/sta-report.json"
    fi
    printf '%s\n' '{"schema_version": 1, "error": {"command": "sta", "message": "openroad sta run failed: [ERROR ODB-0421] DEF parser returns an error! -- openroad invocation: {\"argv\": [\"openroad\"], \"invocation_id\": \"0\"}"}}' >&2
    exit 1
fi
echo "the stand-in klt answers --version and sta only" >&2
exit 1
