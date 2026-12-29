read_lef technology.lef
read_lef macros.lef
read_liberty cells.lib
read_def routed.def

# Use uniform RC values for this connectivity test.
foreach layer [[ord::get_db_tech] getLayers] {
    if {[$layer getType] eq "ROUTING"} {
        $layer setResistance 0.1
        $layer setCapacitance 0.001
        $layer setEdgeCapacitance 0.001
    }
}
extract_parasitics -lef_rc -version 2.0
write_spef routed.spef
read_spef routed.spef

# Expand OpenRCX's name map. A syntactically valid SPEF can still omit
# individual terminals. Compare endpoints on each of the four wired nets.
set endpoints {}
set spef [open routed.spef]
while {[gets $spef line] >= 0} {
    if {[regexp {^(\*\d+) (\S+)$} $line -> id name]} {
        set names($id) $name
    } elseif {[regexp {^\*D_NET (\*\d+) } $line -> id]} {
        set net $names($id)
    } elseif {[regexp {^\*I (\*\d+):(\S+) } $line -> id pin]} {
        lappend endpoints [list $net $names($id)/$pin]
    } elseif {[regexp {^\*P (\S+) } $line -> port]} {
        lappend endpoints [list $net $port]
    }
}
close $spef
set expected {{n1 u0/Y} {n1 u1/A} {n1 out_y} {n2 u4/A} {n2 u5/A}
              {n3 u2/Y} {n3 u6/A} {n4 in_a} {n4 u7/A}}
if {[lsort $endpoints] ne [lsort $expected]} {
    error "expected SPEF endpoints $expected, found $endpoints"
}
