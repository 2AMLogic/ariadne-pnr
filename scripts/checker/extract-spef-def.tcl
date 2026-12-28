# Writes the parasitics of a routed DEF with OpenRCX, from the LEF pair and
# the DEF alone, with no checkpoint. The rule file is the one the pinned
# OpenROAD image ships for sky130hd; it is read in place, never copied here.
#
# TECH_LEF, CELL_LEF, DEF, RULES and OUT come from the environment (the
# openroad wrapper forwards OPENROAD_* variables into its container).
read_lef $::env(OPENROAD_CHECKER_TECH_LEF)
read_lef $::env(OPENROAD_CHECKER_CELL_LEF)
read_def $::env(OPENROAD_CHECKER_DEF)
extract_parasitics -ext_model_file $::env(OPENROAD_CHECKER_RULES)
write_spef $::env(OPENROAD_CHECKER_OUT)
