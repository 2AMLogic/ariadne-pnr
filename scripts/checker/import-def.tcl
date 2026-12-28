# Reads a routed DEF with its LEF pair and lists every imported net with its
# connection count, as tests/routed-import.tcl does for the fixture. It exits
# 1 when a file does not read, and 0 after printing
#   ARIADNE IMPORT OK regular_nets=N special_nets=M connections=K
# A warning or error line in the output is a finding of the run.
#
# TECH_LEF, CELL_LEF and DEF come from the environment (the openroad wrapper
# forwards OPENROAD_* variables into its container).
set failed 0
foreach file [list $::env(OPENROAD_CHECKER_TECH_LEF) $::env(OPENROAD_CHECKER_CELL_LEF)] {
    if {[catch {read_lef $file} message]} {
        puts "ARIADNE READ FAILED $file: $message"
        set failed 1
    }
}
if {[catch {read_def $::env(OPENROAD_CHECKER_DEF)} message]} {
    puts "ARIADNE READ FAILED $::env(OPENROAD_CHECKER_DEF): $message"
    set failed 1
}
set block [ord::get_db_block]
if {$failed || $block eq ""} {
    puts "ARIADNE IMPORT FAILED"
    exit 1
}
set regular 0
set special 0
set connections 0
foreach net [$block getNets] {
    set count [llength [$net getITerms]]
    incr count [llength [$net getBTerms]]
    incr connections $count
    if {[$net isSpecial]} {
        incr special
    } else {
        incr regular
    }
}
puts "ARIADNE IMPORT OK regular_nets=$regular special_nets=$special connections=$connections"
exit 0
