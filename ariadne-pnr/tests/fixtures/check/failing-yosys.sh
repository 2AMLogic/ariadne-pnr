#!/bin/sh
# A stand-in for a Yosys that cannot read a netlist: it answers `-V`, and
# otherwise fails with a message naming the source and output files of the
# script it was given.
if [ "$1" = -V ]; then
    echo "Yosys 0.0 (stand-in)"
    exit 0
fi
printf '%s\n' "$3" | sed -n \
    -e 's/^read_verilog \(.*\);$/\1:1: ERROR: syntax error/p' \
    -e 's/^write_json \(.*\);$/not written: \1/p' >&2
exit 1
