# The worst hold and setup slack of every timing endpoint of a placed or
# routed design, with a propagated clock and every port timed against it. LEF,
# LIB, DEF, CLOCK_PORT, PERIOD, INPUT_DELAY and OUTPUT_DELAY come from the
# environment. The wire parasitics come from the SPEF file when that is set,
# and otherwise from the placement with the RC script of the platform, which
# reads the variables that the name and value pairs of RC_ENV set. Times are
# in ns.
#
# One line per endpoint and check:
#   ARIADNE SLACK hold|setup SLACK STARTPOINT ENDPOINT
# An instance pin is spelled instance/pin and a port by its name. The count of
# lines after each check tells a complete log from a cut one.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_liberty $::env(OPENROAD_CHECKER_LIB)
read_def $::env(OPENROAD_CHECKER_DEF)
set port $::env(OPENROAD_CHECKER_CLOCK_PORT)
create_clock -name $port -period $::env(OPENROAD_CHECKER_PERIOD) [get_ports $port]
set_propagated_clock [get_clocks $port]
set data {}
foreach input [all_inputs] {
    if {[get_full_name $input] ne $port} { lappend data $input }
}
if {[llength $data]} { set_input_delay $::env(OPENROAD_CHECKER_INPUT_DELAY) -clock $port $data }
if {[llength [all_outputs]]} {
    set_output_delay $::env(OPENROAD_CHECKER_OUTPUT_DELAY) -clock $port [all_outputs]
}
if {[info exists ::env(OPENROAD_CHECKER_SPEF)]} {
    read_spef $::env(OPENROAD_CHECKER_SPEF)
} else {
    foreach {name value} $::env(OPENROAD_CHECKER_RC_ENV) { set ::env($name) $value }
    source $::env(OPENROAD_CHECKER_RC)
    estimate_parasitics -placement
}
set sta_report_default_digits 6
foreach {check delay} {hold min setup max} {
    set count 0
    foreach path [find_timing_paths -path_delay $delay -unique_paths_to_endpoint -group_path_count 1000000] {
        set start [get_property $path startpoint]
        set end [get_property $path endpoint]
        puts "ARIADNE SLACK $check [get_property $path slack] [get_full_name $start] [get_full_name $end]"
        incr count
    }
    puts "ARIADNE SLACKS $check $count"
}
if {[info exists ::env(OPENROAD_CHECKER_PATHS)]} {
    report_checks -path_delay min -fields {slew cap net} -format full_clock_expanded \
        -group_path_count $::env(OPENROAD_CHECKER_PATHS)
}
