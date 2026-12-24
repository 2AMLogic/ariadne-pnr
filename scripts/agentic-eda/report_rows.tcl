proc check_types_violators {text} {
    set rows 0
    set heading {}
    set number 0
    foreach line [split $text "\n"] {
        incr number
        set line [string trimright $line]
        if {[string trim $line] eq ""} {
            continue
        }
        if {[regexp {\(VIOLATED\)$} $line]} {
            incr rows
            continue
        }
        if {$rows > 0} {
            error "line $number follows the violator rows and is not one: [string trim $line]"
        }
        lappend heading $line
    }
    if {$rows == 0 && $heading eq ""} {
        return 0
    }
    if {[llength $heading] != 3
        || ![string match "Pin*" [string trim [lindex $heading 1]]]
        || ![regexp {^-+$} [string trim [lindex $heading 2]]]} {
        error "the report does not open with a title, column names and a rule: [string trim [join $heading /]]"
    }
    return $rows
}

proc check_types_worst {text title} {
    set lines [split $text "\n"]
    set number 0
    foreach line $lines {
        if {[string trim $line] eq $title} {
            set worst [check_types_block [lrange $lines [expr {$number + 1}] end]]
            if {[dict size $worst]} {
                return $worst
            }
        }
        incr number
    }
    return {}
}

proc check_types_block {lines} {
    set block {}
    foreach line $lines {
        set line [string trim $line]
        if {$line eq ""} {
            if {[llength $block]} {
                break
            }
            continue
        }
        lappend block $line
    }
    set pin ""
    set pin_at 0
    set at 0
    foreach line $block {
        incr at
        # The pin line ends with its worst edge, rising or falling.
        if {[regexp {^Pin\s+(\S+)\s*[\^v]?$} $line -> name]} {
            set pin $name
            set pin_at $at
        } elseif {[regexp {^Slack\s+(\S+)\s+\((MET|VIOLATED)\)$} $line -> slack verdict]} {
            if {$pin eq ""} {
                return {}
            }
            return [dict create pin $pin \
                limit [lindex $block $pin_at end] \
                value [lindex $block [expr {$pin_at + 1}] end] \
                slack $slack verdict $verdict]
        } elseif {[regexp {^(\S+)\s+(\S+)\s+(\S+)\s+(\S+)\s+\((MET|VIOLATED)\)$} $line \
                  -> pin limit value slack verdict]} {
            return [dict create pin $pin limit $limit value $value slack $slack verdict $verdict]
        }
    }
    return {}
}
