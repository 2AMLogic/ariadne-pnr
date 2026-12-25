# Writes the submission's parasitics with OpenRCX, from the routed checkpoint
# klt place-and-route leaves. The rule file is the one the pinned OpenROAD
# image ships for sky130hd; it is read in place, never copied here.
#
# ODB, RULES and OUT come from the environment (the openroad wrapper forwards
# OPENROAD_* variables into its container).
read_db $::env(OPENROAD_CHECKER_DB)
extract_parasitics -ext_model_file $::env(OPENROAD_CHECKER_RULES)
write_spef $::env(OPENROAD_CHECKER_OUT)
