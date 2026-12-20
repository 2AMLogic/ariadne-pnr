# Some OpenROAD versions evaluate command-line scripts with an empty info script.
set script [info script]
if {$script eq ""} {
    set script tests/openroad-import.tcl
    if {![file exists $script]} {
        set script openroad-import.tcl
    }
}
set fixtures [file join [file dirname [file normalize $script]] fixtures sky130_like]
cd $fixtures
set failed 0
foreach file {technology.lef macros.lef} {
    if {[catch {read_lef $file} message]} {
        puts "ARIADNE READ FAILED $file: $message"
        set failed 1
    }
}
if {[catch {read_def design.def} message]} {
    puts "ARIADNE READ FAILED design.def: $message"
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
        set kind special
    } else {
        incr regular
        set kind regular
    }
    puts "ARIADNE NET [$net getName] $kind $count"
}
puts "ARIADNE IMPORT OK regular_nets=$regular special_nets=$special connections=$connections"
exit 0
