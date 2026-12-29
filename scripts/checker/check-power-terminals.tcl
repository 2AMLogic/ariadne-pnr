# A diagnostic beside check-power.tcl, not a check of the DEF as written. It
# adds in memory one top-level pin to each supply, over the first met5 strap
# of the net, and runs check_power_grid again: PSM starts from such a pin, so
# the run tells whether the grid itself is connected. Nothing is written.
foreach lef $::env(OPENROAD_CHECKER_LEF) { read_lef $lef }
read_def $::env(OPENROAD_CHECKER_DEF)
set block [ord::get_db_block]
foreach name $::env(OPENROAD_CHECKER_SUPPLIES) {
  set net [$block findNet $name]
  set strap ""
  foreach wire [$net getSWires] {
    foreach box [$wire getWires] {
      if { $strap eq "" && ![$box isVia] && [[$box getTechLayer] getName] eq "met5" } {
        set strap $box
      }
    }
  }
  set term [odb::dbBTerm_create $net $name]
  $term setSigType [$net getSigType]
  set pin [odb::dbBPin_create $term]
  odb::dbBox_create $pin [$strap getTechLayer] [$strap xMin] [$strap yMin] [$strap xMax] [$strap yMax]
  $pin setPlacementStatus FIRM
  if { [catch { check_power_grid -net $name } message] } {
    puts "ARIADNE POWER_GRID $name failed: $message"
  } else {
    puts "ARIADNE POWER_GRID $name passed"
  }
}
