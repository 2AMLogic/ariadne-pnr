Text `report_check_types` wrote in the image pinned in `container.sh`
(OpenROAD `26Q3-1510-g6cb3f2b704`) for the design in `forced_violations/`.

| File | Command | Result |
|---|---|---|
| `*.rpt` | `-violators -no_line_splits` with one check type | the violators of `forced.sdc`, or nothing |
| `probe_*.txt` | `-verbose` with one check type, written to a file | the worst check of a type that has a limit, or nothing |
| `verbose_*.txt` | `-verbose`, captured into a variable | the same checks in the table form the tool uses for a terminal |

`plain.sdc` sets no limit and `forced.sdc` sets three; see
`forced_violations.py` for the counts each must give.
