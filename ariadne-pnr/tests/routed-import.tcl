# Reads a routed DEF of the SKY130-like routing fixture with OpenROAD and
# lists every imported net with its connection count. Run from the directory
# that holds technology.lef, macros.lef and routed.def, since some OpenROAD
# versions evaluate a command-line script with an empty info script:
#
#   openroad -no_init -exit routed-import.tcl
#
# The script exits 1 when a file does not read, and 0 after printing
#   ARIADNE IMPORT OK regular_nets=N special_nets=M connections=K
# A warning or error line is a failed import for the test that runs it.
set failed 0
foreach file {technology.lef macros.lef} {
    if {[catch {read_lef $file} message]} {
        puts "ARIADNE READ FAILED $file: $message"
        set failed 1
    }
}
if {[catch {read_def routed.def} message]} {
    puts "ARIADNE READ FAILED routed.def: $message"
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
