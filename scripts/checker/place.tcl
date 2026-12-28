# Places the reference floorplan DEF with OpenROAD's global and detailed
# placers, each at its default settings, and writes the design before and
# after legalization. Each wall time covers only its placement command.
#
# LEF, DEF, GLOBAL and OUT come from the environment (the openroad wrapper
# forwards OPENROAD_* variables into its container); LEF lists the technology
# LEF and then the cell LEF.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_def $::env(OPENROAD_CHECKER_DEF)
set global_started [clock milliseconds]
global_placement
set global_ms [expr { [clock milliseconds] - $global_started }]
write_def $::env(OPENROAD_CHECKER_GLOBAL)
set detailed_started [clock milliseconds]
detailed_placement
set detailed_ms [expr { [clock milliseconds] - $detailed_started }]
write_def $::env(OPENROAD_CHECKER_OUT)
puts "ARIADNE PLACE global_s [expr { $global_ms / 1000.0 }] detailed_s [expr { $detailed_ms / 1000.0 }]"
