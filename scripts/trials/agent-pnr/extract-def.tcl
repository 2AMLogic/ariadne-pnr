# Writes a submission's parasitics with OpenRCX from its routed DEF, for the
# agent place-and-route trial. The rule file is the one the pinned OpenROAD
# image ships for sky130hd; it is read in place, never copied here.
#
# OPENROAD_TRIAL_TECH, OPENROAD_TRIAL_CELLS, OPENROAD_TRIAL_DEF,
# OPENROAD_TRIAL_RULES and OPENROAD_TRIAL_OUT come from the environment (the
# openroad wrapper forwards OPENROAD_* variables into its container).
read_lef $::env(OPENROAD_TRIAL_TECH)
read_lef $::env(OPENROAD_TRIAL_CELLS)
read_def $::env(OPENROAD_TRIAL_DEF)
extract_parasitics -ext_model_file $::env(OPENROAD_TRIAL_RULES)
write_spef $::env(OPENROAD_TRIAL_OUT)
