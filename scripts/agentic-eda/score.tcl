# Score one routed layout with OpenROAD, writing JSON.
#
#   openroad -no_init -exit caller.tcl
#
# where caller.tcl defines an `opts` dict with keys lef (list), lib (list),
# def, out, report-dir, and optionally sdc, rcx-rules, activity, cc-model and
# expected-top, then sources this file. score.py writes that caller.
#
# The layout is read from its DEF alone, because that is the submitted
# object; the netlist is checked against it separately. Timing is reported
# twice: under the constraints file as written (ideal clock) and again with
# the clock tree in the layout propagated. Every check writes a number or an
# explicit "unverified" with the reason, never a silent pass.

# OpenROAD passes no arguments to a command file, so the caller writes a
# short Tcl script that defines the `opts` dict and sources this file.
if {![info exists opts]} {
    puts stderr "score.tcl: define the opts dict before sourcing this file"
    exit 2
}
set defaults {
    sdc {}
    rcx-rules {}
    activity 0.2
    cc-model 101
    expected-top {}
}
dict for {name value} $defaults {
    if {![dict exists $opts $name]} {
        dict set opts $name $value
    }
}
foreach name {lef lib} {
    if {![dict exists $opts $name]} {
        dict set opts $name {}
    }
}
foreach required {def out report-dir} {
    if {[dict get $opts $required] eq ""} {
        puts stderr "score.tcl: --$required is required"
        exit 2
    }
}
source [file join [file dirname [info script]] report_rows.tcl]

proc jstr {text} {
    set text [string map [list \\ \\\\ \" \\\" \n \\n \r \\r \t \\t] $text]
    return "\"$text\""
}

proc infinite {value} {
    # The tool prints INF, or -Inf, when it timed no path.
    return [string match -nocase inf* [string trimleft $value +-]]
}

proc jnum {value} {
    # Tcl counts Inf and NaN as doubles; JSON has neither.
    set magnitude [string trimleft $value +-]
    if {[string is double -strict $value]
        && ![infinite $value]
        && ![string match -nocase nan* $magnitude]} {
        return $value
    }
    return null
}

proc jobj {pairs} {
    set parts {}
    dict for {key value} $pairs {
        lappend parts "[jstr $key]:$value"
    }
    return "\{[join $parts ,]\}"
}

proc jarr {items} {
    return "\[[join $items ,]\]"
}

proc unverified {reason} {
    return [jobj [dict create status [jstr unverified] reason [jstr $reason]]]
}

proc verified {pairs} {
    return [jobj [dict create status [jstr verified] {*}$pairs]]
}

proc report_to_variable {args} {
    # Run one report command and return what it printed.
    set name "__capture_[incr ::capture_count]"
    with_output_to_variable $name [list {*}$args]
    set text [set $name]
    unset $name
    return $text
}

proc tail_number {text} {
    set fields [lindex [split [string trimright $text] "\n"] end]
    set value [lindex $fields end]
    if {[string is double -strict $value]} {
        return $value
    }
    error "no number at the end of: [string trim $text]"
}

proc slack_metrics {} {
    # Worst and total negative slack, plus the worst slack itself so a clean
    # design still shows its margin.
    set metrics {}
    foreach {label arguments} {
        setup {-max}
        hold {-min}
    } {
        dict set metrics $label-wns \
            [jnum [tail_number [report_to_variable report_wns {*}$arguments -digits 6]]]
        dict set metrics $label-tns \
            [jnum [tail_number [report_to_variable report_tns {*}$arguments -digits 6]]]
        set worst [tail_number [report_to_variable report_worst_slack {*}$arguments -digits 6]]
        if {[infinite $worst]} {
            error "OpenROAD timed no $label path, so the worst $label slack is infinite"
        }
        dict set metrics $label-worst_slack [jnum $worst]
    }
    return $metrics
}

proc write_path_report {path corner label} {
    set args [list -path_delay $corner -format full_clock_expanded \
        -fields {capacitance slew fanout} -digits 4 -no_line_splits]
    report_checks {*}$args > $path
}

proc file_text {path} {
    if {![file exists $path]} {
        error "$path was not written"
    }
    set handle [open $path r]
    set text [read $handle]
    close $handle
    return $text
}

proc count_lines {path} {
    set count 0
    foreach line [split [file_text $path] "\n"] {
        if {[string trim $line] ne ""} {
            incr count
        }
    }
    return $count
}

proc clock_table {} {
    # What the tool holds after read_sdc: the period every slack below used.
    set rows {}
    foreach clock [all_clocks] {
        set sources {}
        foreach pin [$clock sources] {
            lappend sources [get_full_name $pin]
        }
        lappend rows [jobj [dict create \
            name [jstr [get_property $clock name]] \
            period_ns [jnum [expr {round([$clock period] * 1e15) / 1e6}]] \
            propagated [expr {[$clock is_propagated] ? "true" : "false"}] \
            sources [jarr [lmap source $sources {jstr $source}]]]]
    }
    return [jarr $rows]
}

proc timing_stage {sdc label report_dir} {
    read_sdc $sdc
    set metrics [dict create \
        status [jstr verified] \
        clock [jstr [expr { $label eq "ideal" ? "ideal, as written in the SDC" : "propagated through the routed tree" }]]]
    dict set metrics clocks [clock_table]
    dict set metrics slack [jobj [slack_metrics]]
    foreach {corner tag} {max setup min hold} {
        set path [file join $report_dir "worst_${label}_$tag.rpt"]
        write_path_report $path $corner $tag
        dict set metrics "worst_${tag}_path_report" [jstr [file tail $path]]
    }
    return $metrics
}

proc main {opts} {
    global report_dir
    set report_dir [dict get $opts report-dir]
    file mkdir $report_dir
    set result [dict create]

    foreach lef [dict get $opts lef] {
        read_lef $lef
    }
    foreach lib [dict get $opts lib] {
        read_liberty $lib
    }
    read_def [dict get $opts def]

    set block [ord::get_db_block]
    set tech [ord::get_db_tech]
    set dbu [$tech getDbUnitsPerMicron]
    set die [$block getDieArea]

    set expected [dict get $opts expected-top]
    set top [$block getName]
    set top_ok [expr {$expected eq "" || $expected eq $top}]
    dict set result design [jobj [dict create \
        name [jstr $top] \
        matches_expected_top [expr {$top_ok ? "true" : "false"}] \
        dbu_per_micron [jnum $dbu] \
        die_um [jarr [list \
            [jnum [expr {double([$die xMax] - [$die xMin]) / $dbu}]] \
            [jnum [expr {double([$die yMax] - [$die yMin]) / $dbu}]]]] \
        instances [jnum [llength [$block getInsts]]] \
        nets [jnum [llength [$block getNets]]] \
        ports [jnum [llength [$block getBTerms]]]]]

    # Placement legality. The tool writes its report only when it finds
    # something, so a clean run leaves no file.
    set placement_report [file join $report_dir "placement_violations.rpt"]
    set tool_ok [catch {check_placement -report_file_name $placement_report} message]
    set violations 0
    set placement_status verified
    set placement_extra {}
    if {[file exists $placement_report]} {
        set text [file_text $placement_report]
        # 123 is the code point of the opening brace.
        set is_json [string equal [string index [string trimleft $text] 0] [format %c 123]]
        if {$is_json} {
            # With many markers the tool writes JSON, one shape per marker,
            # and stops at the maximum it names; a line count is no count.
            set violations [regexp -all {"shape"} $text]
            dict set placement_extra report_format [jstr json]
            dict set placement_extra markers_capped \
                [expr {$violations >= 10000 ? "true" : "false"}]
        } else {
            set violations [count_lines $placement_report]
        }
    }
    if {$tool_ok && $violations == 0} {
        set placement_status [unverified "check_placement failed without a report: $message"]
    }
    dict set result placement [expr {$placement_status eq "verified"
        ? [verified [dict create \
            violations [jnum $violations] \
            tool_message [jstr $message] \
            report [jstr [file tail $placement_report]] \
            {*}$placement_extra]]
        : $placement_status}]

    # Routing completeness, from the wires in the DEF. A net with a single
    # connection has nothing to join and is counted apart, not as unrouted.
    set signal_nets 0
    set unrouted 0
    set unrouted_examples {}
    set dangling 0
    foreach net [$block getNets] {
        if {[$net getSigType] ne "SIGNAL"} {
            continue
        }
        incr signal_nets
        set connections [expr {[llength [$net getITerms]] + [llength [$net getBTerms]]}]
        if {$connections < 2} {
            incr dangling
        }
        if {[$net getWire] eq "NULL" && $connections >= 2} {
            incr unrouted
            if {[llength $unrouted_examples] < 20} {
                lappend unrouted_examples [$net getName]
            }
        }
    }
    set routed_message ""
    catch {design_is_routed -verbose} routed_message
    dict set result routing [verified [dict create \
        signal_nets [jnum $signal_nets] \
        nets_with_fewer_than_two_connections [jnum $dangling] \
        unrouted_signal_nets [jnum $unrouted] \
        unrouted_examples [jarr [lmap n $unrouted_examples {jstr $n}]] \
        tool_reports_fully_routed [jstr [string trim $routed_message]]]]


    set wire_report [file join $report_dir "wire_length_by_layer.rpt"]
    report_wire_length -detailed_route -summary -file $wire_report
    dict set result wire_length [verified [dict create \
        source [jstr "OpenROAD report_wire_length -detailed_route"] \
        report [jstr [file tail $wire_report]]]]

    set axioms [catch {report_to_variable check_axioms} axioms_message]
    dict set result netlist_axioms [verified [dict create \
        exit_status [jnum $axioms] message [jstr $axioms_message]]]
    set floating [file join $report_dir "floating_nets.rpt"]
    report_floating_nets -verbose > $floating
    dict set result floating_nets [verified [dict create \
        report_lines [jnum [count_lines $floating]] \
        report [jstr [file tail $floating]]]]

    # Parasitics.
    set rcx [dict get $opts rcx-rules]
    set parasitics ""
    set have_parasitics 0
    if {$rcx eq ""} {
        set parasitics [unverified "no extraction rule deck was supplied"]
    } else {
        define_process_corner -ext_model_index 0 X
        set cc [dict get $opts cc-model]
        set extraction_failed [catch {
            set_extraction_rules_file $rcx
            extract_parasitics -corner_cnt 1 -cc_model $cc
        } extraction_message]
        set spef [file join $report_dir "parasitics.spef"]
        catch {write_spef $spef}
        if {$extraction_failed} {
            set parasitics [unverified "extraction failed: $extraction_message"]
        } else {
            set have_parasitics 1
            set parasitics [verified [dict create \
                rule_deck [jstr [file tail $rcx]] \
                coupling_model [jnum $cc] \
                tool_message [jstr [string trim $extraction_message]]]]
        }
    }
    dict set result parasitics $parasitics

    # Timing, power and electrical checks need constraints and liberty timing.
    set sdc [dict get $opts sdc]
    set constraints ""
    set timing_ok 0
    if {$sdc eq ""} {
        set constraints [unverified "no constraints file was supplied"]
    } elseif {!$have_parasitics} {
        set constraints [unverified "timing needs extracted parasitics"]
    } else {
        set ideal_status [catch {timing_stage $sdc ideal $report_dir} ideal_value]
        if {$ideal_status} {
            set constraints [unverified "timing under the constraints as written failed: $ideal_value"]
        } else {
            set propagated_status [catch {
                set_propagated_clock [all_clocks]
                set stage [dict create \
                    status [jstr verified] \
                    clock [jstr "propagated through the routed tree"]]
                dict set stage clocks [clock_table]
                dict set stage slack [jobj [slack_metrics]]
                foreach {corner tag} {max setup min hold} {
                    set path [file join $report_dir "worst_propagated_$tag.rpt"]
                    write_path_report $path $corner $tag
                    dict set stage "worst_${tag}_path_report" [jstr [file tail $path]]
                }
                set stage
            } propagated_value]
            set metrics [dict create ideal [jobj $ideal_value]]
            if {$propagated_status} {
                dict set metrics propagated [unverified $propagated_value]
            } else {
                dict set metrics propagated [jobj $propagated_value]
            }
            set setup_report [report_to_variable check_setup \
                -unconstrained_endpoints -no_input_delay -no_output_delay \
                -no_clock -multiple_clock -loops]
            dict set metrics constraint_check [jstr [string trim $setup_report]]
            dict set metrics conditions [jobj [dict create \
                corner [jstr "typical liberty only"] \
                derating [jstr "none: single corner, no variation tables"]]]
            set constraints [verified $metrics]
            set timing_ok 1
        }
    }
    dict set result timing $constraints

    dict set result power [unverified "power needs constraints and parasitics"]
    dict set result electrical [unverified "electrical checks need constraints and parasitics"]
    # The instance area comes from the LEF alone.
    if {[catch {
        set area_text [report_to_variable report_design_area]
    } area_message]} {
        dict set result area [unverified $area_message]
    } else {
        dict set result area [verified [dict create report [jstr [string trim $area_text]]]]
    }
    if {$timing_ok} {
        set activity [dict get $opts activity]
        if {[catch {
            set_power_activity -input -activity $activity -duty 0.5
        } activity_message]} {
            dict set result power [unverified "activity failed: $activity_message"]
        } elseif {[catch {
            set power_text [report_to_variable report_power -format json]
        } power_message]} {
            dict set result power [unverified "report_power failed: $power_message"]
        } else {
            dict set result power [verified [dict create \
                input_activity [jnum $activity] \
                input_duty 0.5 \
                report [jstr [string trim $power_text]]]]
        }

        set electrical {}
        foreach {rule flags title} {
            max_transition {-max_slew} {max slew}
            max_capacitance {-max_capacitance} {max capacitance}
            max_fanout {-max_fanout} {max fanout}
        } {
            set path [file join $report_dir "drv_${rule}.rpt"]
            set probe [file join $report_dir "drv_${rule}_limit.txt"]
            file delete -force $probe
            if {[catch {
                report_check_types -violators -no_line_splits {*}$flags > $path
                set text [file_text $path]
                set rows [check_types_violators $text]
                set worst [check_types_worst $text $title]
                if {$rows == 0} {
                    report_check_types -verbose {*}$flags > $probe
                    set worst [check_types_worst [file_text $probe] $title]
                }
            } rule_message]} {
                dict set electrical $rule [unverified $rule_message]
                continue
            }
            if {[dict size $worst] == 0} {
                dict set electrical $rule [unverified "no $title limit is loaded: the check compared no pin, so its empty report is no result"]
                continue
            }
            dict set electrical $rule [verified [dict create \
                violators [jnum $rows] \
                limit_probe [jobj [dict create \
                    pin [jstr [dict get $worst pin]] \
                    limit [jnum [dict get $worst limit]] \
                    value [jnum [dict get $worst value]] \
                    slack [jnum [dict get $worst slack]] \
                    verdict [jstr [dict get $worst verdict]]]] \
                report [jstr [file tail $path]]]]
        }
        dict set result electrical [jobj $electrical]
    }

    set handle [open [dict get $opts out] w]
    puts $handle [jobj $result]
    close $handle
    return $top_ok
}

set failure ""
set top_ok 1
if {[catch {main $opts} top_ok]} {
    set failure $top_ok
}
if {$failure ne ""} {
    puts stderr "score.tcl: $failure\n$::errorInfo"
    set handle [open [dict get $opts out] w]
    puts $handle [jobj [dict create error [jstr $failure]]]
    close $handle
    exit 1
}
if {!$top_ok} {
    puts stderr "score.tcl: the DEF design name is not the expected top"
    exit 1
}
exit 0
