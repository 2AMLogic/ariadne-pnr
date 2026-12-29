# The rising-edge arrival at every register clock pin of a placed design, with
# a propagated clock and wire parasitics estimated from the placement. LEF,
# LIB, RC, DEF, CLOCK_PORT and PERIOD come from the environment. Arrivals are
# in ns, the smallest and the largest of the analysis, then the pin's largest
# rise transition.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_liberty $::env(OPENROAD_CHECKER_LIB)
read_def $::env(OPENROAD_CHECKER_DEF)
set port $::env(OPENROAD_CHECKER_CLOCK_PORT)
create_clock -name $port -period $::env(OPENROAD_CHECKER_PERIOD) [get_ports $port]
set_propagated_clock [get_clocks $port]
source $::env(OPENROAD_CHECKER_RC)
estimate_parasitics -placement
set sta_report_default_digits 6
foreach pin [all_registers -clock_pins] {
    puts "ARIADNE ARRIVAL [get_full_name $pin] [get_property $pin arrival_min_rise] [get_property $pin arrival_max_rise] [get_property $pin slew_max_rise]"
}
