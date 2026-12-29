# OpenROAD's clock tree synthesis on the placed DEF, then its detailed placer,
# which legalizes the inserted cells. LEF, LIB, RC, DEF, OUT, CLOCK_PORT,
# PERIOD, BUFFERS and ROOT come from the environment (the openroad wrapper
# forwards OPENROAD_* variables into its container).
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_liberty $::env(OPENROAD_CHECKER_LIB)
read_def $::env(OPENROAD_CHECKER_DEF)
set port $::env(OPENROAD_CHECKER_CLOCK_PORT)
create_clock -name $port -period $::env(OPENROAD_CHECKER_PERIOD) [get_ports $port]
source $::env(OPENROAD_CHECKER_RC)
clock_tree_synthesis -buf_list $::env(OPENROAD_CHECKER_BUFFERS) \
    -root_buf $::env(OPENROAD_CHECKER_ROOT)
detailed_placement
write_def $::env(OPENROAD_CHECKER_OUT)
