"""Run the physical stages from the mapped netlist and check them with
OpenROAD and `klt equiv`. A design with routing settings also builds a GDS
and SPEF submission and runs `ariadne-check`. See `docs/sky130-block.md`
for the counter and `docs/pre-route-serv-sky130.md` for SERV.

Two runs from synthesis must agree on every engine DEF, netlist and report.
Routed chains also compare the GDS, SPEF, checker request and checker report.
Wall times are kept separately in `times.json`."""

import json
import re
import shutil
import sys
import tempfile
from pathlib import Path

import cts
import hold
import place
import run as driver

HERE = Path(__file__).resolve().parent
LEF = place.LEF
# Power binds the pins of all instances, including CTS buffers and fillers.
PRE_ROUTE = ("floorplan", "pins", "tap", "place", "cts", "fill", "power")
STAGES = (*PRE_ROUTE, "route")
# The stage a design with `hold` settings runs between CTS and fill. It shares
# the number of the CTS stage, so that the other names stay as they are.
HOLD = "hold"
PLACED = (*STAGES[STAGES.index("place"):], HOLD)
# The LEF statement of the cell LEF that OpenROAD warns about on every read.
LEF_WARNING = "[WARNING ODB-0220]"


def def_name(stage):
    return f"{STAGES.index('cts' if stage == HOLD else stage) + 1}-{stage}.def"


def sequence(settings):
    """The stages that a design with these settings runs, in order."""
    ran = []
    for stage in STAGES if "route" in settings else PRE_ROUTE:
        ran.append(stage)
        if stage == "cts" and "hold" in settings:
            ran.append(HOLD)
    return tuple(ran)


def chain(design, work, directory, binaries):
    """One run of the SKY130 chain into `directory`. Returns the build
    directory, the files that two runs must agree on and the wall time of each
    step."""
    run, submission = driver.prepare(design, work, directory)
    steps = {}
    driver.synthesize(run, submission, work, steps)
    for name in (*LEF, "cells.lib"):
        shutil.copyfile(submission / name, run / name)
    floorplan = json.loads((HERE / "designs" / design / "floorplan.json").read_text())
    settings = json.loads((HERE / "designs" / design / "chain.json").read_text())
    run, made, steps = stages(run, work, binaries, floorplan, settings, steps)
    if "route" in settings:
        top = floorplan["hdl_toplevel"]
        check_routed(run, submission, work, binaries, top, made, steps)
    return run, made, steps


def check_routed(run, submission, work, binaries, top, made, steps, *, pdk=None, density_fill=None, **options):
    """Merge and extract the final DEF, run the checker and compare its submission.
    `density_fill` names a request that fills the merged GDS before the check."""
    driver.checker_submission(
        run, submission, work, top,
        reference=run / def_name("pins"), routed=run / def_name("route"),
        netlist=run / "final.v", steps=steps, pdk=pdk, **options,
    )
    # OpenRCX stamps its DATE header with wall time. Keep the original in
    # build/rcx.spef and give the submitted copy a reproducible header.
    spef = submission / "output.spef"
    data, dates = re.subn(
        rb'^\*DATE "[^"\r\n]*"$', b'*DATE "1970-01-01 00:00:00 UTC"', spef.read_bytes(), flags=re.M
    )
    if dates != 1:
        sys.exit(f"expected a single SPEF date in {spef}")
    spef.write_bytes(data)
    if density_fill:
        fill_density(run, submission, work, binaries, density_fill, made, steps)
    steps["check"], report = driver.verdict("check", submission, binaries / "ariadne-check", work, pdk=pdk)
    (submission / "report.json").write_text(report)
    for name in ("output.gds", "output.spef", "request.json", "report.json"):
        made.append(f"../submission/{name}")


def fill_density(run, submission, work, binaries, request, made, steps):
    """Replace the submitted GDS with its filled layout, and keep the merged one."""
    shutil.copyfile(request, run / "density-fill-request.json")
    (submission / "output.gds").replace(run / "unfilled.gds")
    steps["density_fill"], _ = driver.measured(
        "density-fill",
        [
            str(binaries / "ariadne-density-fill"), *place.lef_arguments(LEF), "--def", def_name("route"),
            "--gds", "unfilled.gds", "--request", "density-fill-request.json",
            "--gds-out", str(submission / "output.gds"), "--output", "density-fill.json",
        ],
        run,
        work,
    )  # fmt: skip
    made.extend(["density-fill-request.json", "unfilled.gds", "density-fill.json"])


def stages(run, work, binaries, floorplan, settings, steps):
    """The engine's commands on the `netlist.v`, LEF pair and `cells.lib` of
    the directory `run`. Every PDK choice is in `floorplan` and `settings`."""
    shutil.copyfile(HERE / "cts-rc.tcl", run / "cts-rc.tcl")
    top = floorplan["hdl_toplevel"]
    lef = place.lef_arguments(LEF)
    made = ["netlist.v"]

    def stage(name, program, *arguments, source=None):
        command = [str(binaries / program), *lef]
        if source:
            command += ["--def", def_name(source)]
        command += [*arguments, "--def-out", def_name(name), "--output", f"{name}.json"]
        steps[name], _ = driver.measured(name, command, run, work)
        made.extend([def_name(name), f"{name}.json"])

    shape = floorplan["floorplan"]
    tracks = ["--tracks", shape["tracks"]] if "tracks" in shape else []
    stage(
        "floorplan", "ariadne-init-floorplan",
        "--netlist", "netlist.v", "--top", top, "--site", shape["site"],
        "--utilization", str(shape["utilization_pct"]),
        "--aspect-ratio", str(shape["aspect_ratio"]), *tracks,
        "--core-margin", str(shape["core_margin_um"]),
    )  # fmt: skip
    pins = settings["pins"]
    depth = ["--depth", str(pins["depth_dbu"])] if "depth_dbu" in pins else []
    stage(
        "pins", "ariadne-place-pins", "--hor-layer", pins["hor_layer"],
        "--ver-layer", pins["ver_layer"], *depth, source="floorplan",
    )  # fmt: skip
    stage(
        "tap", "ariadne-tap", "--tap", settings["tap"]["macro"],
        "--max-distance", str(settings["tap"]["max_distance_dbu"]), source="pins",
    )  # fmt: skip
    stage("place", "ariadne-place", source="tap")

    # The clock tree request, with the load limits `run.py cts` requires of
    # SERV: a buffer at its limit hands on the transition it was modelled at.
    text = (run / def_name("place")).read_text()
    port = floorplan["constraints"]["clock_port"]
    components, ports, nets = cts.netlist(text)
    net = ports[port]
    liberty = (run / "cells.lib").read_text()
    pins, _, _ = cts.clock_loads(components, nets, net, port, liberty)
    tree = settings["cts"]
    buffers = [
        cts.buffer_model(liberty, cell, matched=True, slew=tree["slew_ns"])[0]
        for cell in tree["buffers"]
    ]
    steps["layer_rc"], setup = driver.measured_openroad(
        "layer-rc", "cts-rc.tcl", run, work,
        extra_env={"OPENROAD_CHECKER_RC": driver.TOOLS[tree["layer_rc"]]},
    )  # fmt: skip
    request = cts.cts_request(text, net, setup, liberty, buffers, pins, tree["wire_layer"])
    (run / "cts-request.json").write_text(json.dumps(request, indent=2) + "\n")
    made.append("cts-request.json")
    stage("cts", "ariadne-cts", "--request", "cts-request.json", source="place")

    filled = "cts"
    if "hold" in settings:
        repair_hold(run, work, top, liberty, settings, steps, stage)
        made.extend(["hold-request.json", "hold-timing.json", "hold-placed.json"])
        filled = HOLD

    fillers = [part for macro in settings["fillers"] for part in ("--filler", macro)]
    stage("fill", "ariadne-fill", *fillers, source=filled)
    (run / "power-request.json").write_text(json.dumps(settings["power"], indent=2) + "\n")
    made.append("power-request.json")
    stage("power", "ariadne-power", "--request", "power-request.json", source="fill")

    final_stage = "power"
    if "route" in settings:
        x, y = settings["route"]["gcell_size_dbu"]
        stage("route", "ariadne-route", "--gcell-size", str(x), str(y), source="power")
        final_stage = "route"

    steps["verilog"], _ = driver.measured(
        "verilog",
        [
            str(binaries / "ariadne-verilog"), *lef, "--def", def_name(final_stage),
            "--liberty", "cells.lib", "--verilog-out", "final.v", "--output", "verilog.json",
        ],
        run,
        work,
    )  # fmt: skip
    made.extend(["final.v", "verilog.json"])
    return run, made, steps


def repair_hold(run, work, top, liberty, settings, steps, stage):
    """`ariadne-repair` on the hold slacks that OpenSTA gives the placement
    after CTS. `hold-placed.json` keeps the slacks before and after."""
    spec = settings["hold"]
    wires = {
        "rc": driver.TOOLS[settings["cts"]["layer_rc"]],
        "rc_environment": spec["layer_rc_environment"],
    }

    def time(name, source):
        return hold.measure(name, run, work, LEF, def_name(source), spec["constraints"], steps, **wires)

    before = time("time-cts", "cts")
    hold.write(run / "hold-timing.json", hold.evidence(top, before))
    hold.write(run / "hold-request.json", hold.request(liberty, spec))
    stage(
        HOLD, "ariadne-repair", "--hold-request", "hold-request.json",
        "--hold-timing", "hold-timing.json", source="cts",
    )  # fmt: skip
    after = time("time-hold", HOLD)
    hold.write(run / "hold-placed.json", {"before": hold.summary(before), "after": hold.summary(after)})


def openroad(name, script, run, work, stage, extra=None):
    """`script` on the DEF of `stage`. Returns its log and every warning and
    error line of it."""
    lef = [str(run / part) for part in LEF]
    env = {
        "OPENROAD_CHECKER_LEF": " ".join(lef),
        "OPENROAD_CHECKER_TECH_LEF": lef[0],
        "OPENROAD_CHECKER_CELL_LEF": lef[1],
        "OPENROAD_CHECKER_DEF": str(run / def_name(stage)),
    }
    shutil.copyfile(HERE / script, run / script)
    _, log = driver.measured_openroad(name, script, run, work, extra_env=env | (extra or {}))
    log += (run / "logs" / f"{name}.err").read_text()
    findings = [
        line
        for line in log.splitlines()
        if line.startswith(("[WARNING", "[ERROR")) and not line.startswith(LEF_WARNING)
    ]
    return log, findings


def power_grid(name, script, run, work, supplies, stage):
    """What `check_power_grid` said of each supply."""
    log, findings = openroad(
        name, script, run, work, stage, {"OPENROAD_CHECKER_SUPPLIES": " ".join(supplies)}
    )
    verdicts = dict(re.findall(r"^ARIADNE POWER_GRID (\S+) (.+)$", log, re.M))
    if sorted(verdicts) != sorted(supplies):
        sys.exit(f"{script} did not report every supply; see {run}/logs/{name}.out")
    return {"supplies": verdicts, "diagnostics": findings[:20]}


def equivalence(run, work, top):
    """`klt equiv` of the netlist the chain started from and the one written
    from its last DEF."""
    def side(netlist):
        return {"sources": [str(run / netlist)], "top": top, "liberty": str(run / "cells.lib")}

    request = {
        "gold": side("netlist.v"),
        "gate": side("final.v"),
        "engine": "yosys-sequential",
        "timeout_s": 1800,
    }
    (run / "equiv.json").write_text(json.dumps(request, indent=2) + "\n")
    # A counterexample and an inconclusive proof exit nonzero with a report.
    step, out = driver.measured(
        "equiv", ["klt", "equiv", "equiv.json", "--format", "json"], run, work, allowed=range(8)
    )
    try:
        report = json.loads(out)
        return step, {key: report[key] for key in ("status", "engine", "engine_version", "induction_depth")}
    except (ValueError, KeyError):
        sys.exit(f"klt equiv wrote no report; see {run}/logs/equiv.err")


def verify_def(run, work, sequence, settings, top, steps):
    summary = {"stages": {}}
    for stage in sequence:
        _, findings = openroad(f"read-{stage}", "import-def.tcl", run, work, stage)
        log = (run / "logs" / f"read-{stage}.out").read_text()
        imported = re.search(r"^ARIADNE IMPORT OK (.+)$", log, re.M)
        text = (run / def_name(stage)).read_text()
        result = {
            "sha256": driver.sha256(run / def_name(stage)),
            "components": place.def_count(text, "COMPONENTS"),
            "openroad_read": imported[1] if imported else "failed",
            "openroad_errors": sum(line.startswith("[ERROR") for line in findings),
            "openroad_diagnostics": findings[:20],
        }
        if stage in PLACED:
            log, _ = openroad(f"check-{stage}", "check-placement.tcl", run, work, stage)
            result["check_placement"] = place.check_verdict(log)
        summary["stages"][stage] = result

    supplies = [supply["net"] for supply in settings["power"]["supplies"]]
    summary["check_power_grid"] = power_grid("power-grid", "check-power.tcl", run, work, supplies, sequence[-1])
    steps["equiv"], summary["equivalence"] = equivalence(run, work, top)
    return summary


def verification_failures(summary):
    failed = [
        f"OpenROAD did not read the {stage} DEF cleanly"
        for stage, found in summary["stages"].items()
        if found["openroad_read"] == "failed" or found["openroad_errors"]
    ]
    failed += [
        f"check_placement did not pass the {stage} DEF"
        for stage, found in summary["stages"].items()
        if stage in PLACED and found["check_placement"]["verdict"] != "passed"
    ]
    grids = summary["check_power_grid"].get("supplies", {})
    failed += [f"check_power_grid {net}: {verdict}" for net, verdict in grids.items() if verdict != "passed"]
    if summary["equivalence"]["status"] != "equivalent":
        failed.append(f"klt equiv: {summary['equivalence']['status']}")
    return failed


def run(design, work, binaries, *, build=None, settings_name="chain.json", extra_settings=None,
        allow_unverified=False):
    """One attempt in a fresh directory. Publishes `<work>/<design>/chain.json`
    once every stage reads in OpenROAD, `check_placement` passes every placed DEF,
    `check_power_grid` passes both supplies on the final DEF, the netlists are
    equivalent, the routed checker verdict is accepted and the two runs agree.
    `build` runs the chain once, with the settings of `settings_name` and
    `extra_settings`."""
    build = build or chain
    if not (HERE / "designs" / design / settings_name).exists():
        sys.exit(f"no chain settings for {design}")
    settings = json.loads((HERE / "designs" / design / settings_name).read_text()) | (extra_settings or {})
    runs = work / design / "chain-runs"
    runs.mkdir(parents=True, exist_ok=True)
    attempt = Path(tempfile.mkdtemp(prefix="attempt-", dir=runs))
    first, made, steps = build(design, work, attempt / "1", binaries)
    second, repeated_files, repeat = build(design, work, attempt / "2", binaries)
    if made != repeated_files:
        sys.exit(f"two runs listed different artifacts; see {attempt}")
    different = [name for name in made if (first / name).read_bytes() != (second / name).read_bytes()]
    if different:
        sys.exit(f"two runs wrote different {', '.join(different)}; see {attempt}")

    summary = {
        "design": design,
        "versions": {
            "yosys": place.version(work, "yosys", "-V"),
            "klt": place.version(work, "klt", "--version"),
            "openroad": place.version(work, "openroad", "-version"),
            "rustc": place.version(work, "rustc", "--version"),
        },
        "netlist_sha256": driver.sha256(first / "netlist.v"),
    }
    floorplan = settings.get("floorplan") or json.loads((HERE / "designs" / design / "floorplan.json").read_text())
    top = floorplan["hdl_toplevel"]
    summary.update(verify_def(first, work, sequence(settings), settings, top, steps))
    if "route" in settings:
        summary["repeat_verification"] = verify_def(second, work, ["route"], settings, top, repeat)
        routing = json.loads((first / "route.json").read_text())
        report = json.loads((first.parent / "submission" / "report.json").read_text())
        summary["routing"] = routing["totals"]
        summary["check"] = {
            "verdict": report["verdict"],
            "gates": driver.statuses(report),
            "metrics": {metric["name"]: metric.get("value") for metric in report.get("metrics", [])},
        }
        if "hold" in settings:
            summary["hold"] = json.loads((first / "hold-placed.json").read_text())
            summary["hold"]["routed"] = json.loads((first / "hold-routed.json").read_text())
        if "density_fill" in settings:
            summary["density_fill"] = json.loads((first / "density-fill.json").read_text())["layers"]
    summary["repeat"] = {
        "files": made, "identical": True, "sha256": {name: driver.sha256(first / name) for name in made},
    }

    result = json.dumps(summary, indent=2) + "\n"
    (attempt / "times.json").write_text(json.dumps({"1": steps, "2": repeat}, indent=2) + "\n")
    (attempt / "chain.json").write_text(result)
    print(result, end="")
    failed = verification_failures(summary)
    if "repeat_verification" in summary:
        failed.extend(verification_failures(summary["repeat_verification"]))
    if "route" in settings:
        if summary["routing"]["unrouted"] or summary["routing"]["violations"]:
            failed.append("the route left unjoined terminals or violations")
        acceptable = {"pass", "unverified"} if allow_unverified else {"pass"}
        if summary["check"]["verdict"] not in acceptable:
            failed.append(f"ariadne-check: {summary['check']['verdict']}")
    if failed:
        sys.exit(f"{'; '.join(failed)}; see {attempt}")
    pending = attempt / "chain.json.tmp"
    pending.write_text(result)
    pending.replace(work / design / "chain.json")
