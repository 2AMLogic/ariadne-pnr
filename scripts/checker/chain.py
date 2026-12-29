"""Chains the engine's own pre-route commands from a mapped netlist to a
placed, tapped, clock-buffered, filled and powered DEF, and holds the stages
to OpenROAD and to `klt equiv`. `docs/pre-route-serv-sky130.md` records the
results. Run by `run.py chain`.

The whole chain, synthesis included, runs twice in two directories and every
DEF, netlist and report must come out with the same bytes. Wall times are
kept apart, in `times.json`."""

import json
import re
import shutil
import sys
import tempfile
from pathlib import Path

import cts
import place
import run as driver

HERE = Path(__file__).resolve().parent
LEF = place.LEF
# The stages in the order they run. Supply wiring is last: `ariadne-power`
# binds the pins of every instance it finds, the buffers and fillers among
# them.
STAGES = ("floorplan", "pins", "tap", "place", "cts", "fill", "power")
# The stages whose DEF has every instance placed.
PLACED = ("place", "cts", "fill", "power")
# The LEF statement of the cell LEF that OpenROAD warns about on every read.
LEF_WARNING = "[WARNING ODB-0220]"


def def_name(stage):
    return f"{STAGES.index(stage) + 1}-{stage}.def"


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
    return stages(run, work, binaries, floorplan, settings, steps)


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
    stage(
        "floorplan", "ariadne-init-floorplan",
        "--netlist", "netlist.v", "--top", top, "--site", shape["site"],
        "--utilization", str(shape["utilization_pct"]),
        "--aspect-ratio", str(shape["aspect_ratio"]),
        "--core-margin", str(shape["core_margin_um"]),
    )  # fmt: skip
    stage(
        "pins", "ariadne-place-pins", "--hor-layer", settings["pins"]["hor_layer"],
        "--ver-layer", settings["pins"]["ver_layer"], source="floorplan",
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
    steps["layer_rc"], setup = driver.measured(
        "layer-rc", ["openroad", "-no_init", "-exit", "cts-rc.tcl"], run, work,
        extra_env={"OPENROAD_CHECKER_RC": driver.TOOLS[tree["layer_rc"]]},
    )  # fmt: skip
    request = cts.cts_request(text, net, setup, liberty, buffers, pins, tree["wire_layer"])
    (run / "cts-request.json").write_text(json.dumps(request, indent=2) + "\n")
    made.append("cts-request.json")
    stage("cts", "ariadne-cts", "--request", "cts-request.json", source="place")

    fillers = [part for macro in settings["fillers"] for part in ("--filler", macro)]
    stage("fill", "ariadne-fill", *fillers, source="cts")
    (run / "power-request.json").write_text(json.dumps(settings["power"], indent=2) + "\n")
    made.append("power-request.json")
    stage("power", "ariadne-power", "--request", "power-request.json", source="fill")

    steps["verilog"], _ = driver.measured(
        "verilog",
        [
            str(binaries / "ariadne-verilog"), *lef, "--def", def_name("power"),
            "--liberty", "cells.lib", "--verilog-out", "final.v", "--output", "verilog.json",
        ],
        run,
        work,
    )  # fmt: skip
    made.extend(["final.v", "verilog.json"])
    return run, made, steps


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
    _, log = driver.measured(
        name, ["openroad", "-no_init", "-exit", script], run, work, extra_env=env | (extra or {})
    )
    log += (run / "logs" / f"{name}.err").read_text()
    findings = [
        line
        for line in log.splitlines()
        if line.startswith(("[WARNING", "[ERROR")) and not line.startswith(LEF_WARNING)
    ]
    return log, findings


def power_grid(name, script, run, work, supplies):
    """What `check_power_grid` said of each supply."""
    log, findings = openroad(
        name, script, run, work, "power", {"OPENROAD_CHECKER_SUPPLIES": " ".join(supplies)}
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


def run(design, work, binaries, *, build=None, settings_name="chain.json"):
    """One attempt in a fresh directory. Publishes `<work>/<design>/chain.json`
    once every stage reads in OpenROAD, `check_placement` passes every placed DEF,
    `check_power_grid` passes both supplies, the netlists are equivalent and
    the two runs agree. `build` runs the chain once, `chain` by default, with
    the settings of `settings_name`."""
    build = build or chain
    if not (HERE / "designs" / design / settings_name).exists():
        sys.exit(f"no chain settings for {design}")
    settings = json.loads((HERE / "designs" / design / settings_name).read_text())
    runs = work / design / "chain-runs"
    runs.mkdir(parents=True, exist_ok=True)
    attempt = Path(tempfile.mkdtemp(prefix="attempt-", dir=runs))
    first, made, steps = build(design, work, attempt / "1", binaries)
    second, _, repeat = build(design, work, attempt / "2", binaries)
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
        "stages": {},
    }
    for stage in STAGES:
        _, findings = openroad(f"read-{stage}", "import-def.tcl", first, work, stage)
        log = (first / "logs" / f"read-{stage}.out").read_text()
        imported = re.search(r"^ARIADNE IMPORT OK (.+)$", log, re.M)
        text = (first / def_name(stage)).read_text()
        result = {
            "sha256": driver.sha256(first / def_name(stage)),
            "components": place.def_count(text, "COMPONENTS"),
            "openroad_read": imported[1] if imported else "failed",
            "openroad_errors": sum(line.startswith("[ERROR") for line in findings),
            "openroad_diagnostics": findings[:20],
        }
        if stage in PLACED:
            log, _ = openroad(f"check-{stage}", "check-placement.tcl", first, work, stage)
            result["check_placement"] = place.check_verdict(log)
        summary["stages"][stage] = result

    supplies = [supply["net"] for supply in settings["power"]["supplies"]]
    summary["check_power_grid"] = power_grid("power-grid", "check-power.tcl", first, work, supplies)
    floorplan = settings.get("floorplan") or json.loads(
        (HERE / "designs" / design / "floorplan.json").read_text()
    )
    top = floorplan["hdl_toplevel"]
    steps["equiv"], summary["equivalence"] = equivalence(first, work, top)
    summary["repeat"] = {"files": made, "identical": True}

    result = json.dumps(summary, indent=2) + "\n"
    (attempt / "times.json").write_text(json.dumps({"1": steps, "2": repeat}, indent=2) + "\n")
    (attempt / "chain.json").write_text(result)
    print(result, end="")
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
    if failed:
        sys.exit(f"{'; '.join(failed)}; see {attempt}")
    pending = attempt / "chain.json.tmp"
    pending.write_text(result)
    pending.replace(work / design / "chain.json")
