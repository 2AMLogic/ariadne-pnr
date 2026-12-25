# Turns klt's floorplan checkpoint into the reference floorplan DEF: the die,
# rows and tracks with every port placed. The checker compares a submission's
# die and ports with this file, and the baseline is placed and routed from it.
#
# DB and OUT come from the environment (the openroad wrapper forwards
# OPENROAD_* variables into its container).
read_db $::env(OPENROAD_CHECKER_DB)
place_pins -hor_layers met3 -ver_layers met2
write_def $::env(OPENROAD_CHECKER_OUT)
