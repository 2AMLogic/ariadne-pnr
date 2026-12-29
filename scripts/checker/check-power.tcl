# Runs OpenROAD check_power_grid on both supplies of a DEF exactly as it was
# written. A refusal or a failed check is caught, so that both supplies are
# reported and the exit status stays 0: a nonzero status means OpenROAD could
# not read an input. LEF and DEF come from the environment; LEF lists the
# technology LEF and the cell LEF.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_def $::env(OPENROAD_CHECKER_DEF)
foreach net $::env(OPENROAD_CHECKER_SUPPLIES) {
  if { [catch { check_power_grid -net $net } message] } {
    puts "ARIADNE POWER_GRID $net failed: $message"
  } else {
    puts "ARIADNE POWER_GRID $net passed"
  }
}
