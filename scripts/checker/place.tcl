# Places the reference floorplan DEF with OpenROAD's global and detailed
# placers, each at its default settings, and writes the design before and
# after legalization. The wall time of each placer is printed between them.
#
# LEF, DEF, GLOBAL and OUT come from the environment (the openroad wrapper
# forwards OPENROAD_* variables into its container); LEF lists the technology
# LEF and then the cell LEF.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_def $::env(OPENROAD_CHECKER_DEF)
set started [clock milliseconds]
global_placement
set placed [clock milliseconds]
write_def $::env(OPENROAD_CHECKER_GLOBAL)
detailed_placement
set legal [clock milliseconds]
write_def $::env(OPENROAD_CHECKER_OUT)
puts "ARIADNE PLACE global_s [expr { ($placed - $started) / 1000.0 }] detailed_s [expr { ($legal - $placed) / 1000.0 }]"
