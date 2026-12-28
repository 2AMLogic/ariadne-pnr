# Runs OpenROAD check_placement -verbose on a placed DEF. With no violation
# the command prints nothing and returns; otherwise it lists each violation,
# ends with an [ERROR DPL-0033] line and throws. The error is caught so that
# the verdict reaches the log and the exit status stays 0: a nonzero status
# here means OpenROAD could not read an input.
#
# LEF, DEF come from the environment (the openroad wrapper forwards OPENROAD_*
# variables into its container); LEF lists the technology LEF and the cell LEF.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_def $::env(OPENROAD_CHECKER_DEF)
if { [catch { check_placement -verbose } message] } {
  puts "ARIADNE CHECK_PLACEMENT failed: $message"
} else {
  puts "ARIADNE CHECK_PLACEMENT passed"
}
