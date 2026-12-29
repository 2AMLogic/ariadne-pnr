# Runs OpenROAD's detailed-route DRC on a routed DEF, since reading a DEF
# checks no area. Run from the directory that holds technology.lef, macros.lef
# and routed.def:
#
#   openroad -no_init -exit routed-min-area.tcl
#
# The violations are written to drc.rpt, and ARIADNE DRC DONE is printed when
# the check ran to its end.
read_lef technology.lef
read_lef macros.lef
read_def routed.def
drt::check_drc -output_file drc.rpt
puts "ARIADNE DRC DONE"
exit 0
