"""Route and check the committed counter on the pinned GF180MCU library."""

import argparse
import functools
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import chain
import cts
import hold
import place
import run as driver
from run import HERE, MANIFEST, fetch, openroad_shim, pdk_root, pinned

REPO = HERE.parent.parent
SETTINGS = "chain-gf180mcuD.json"
HOLD_SETTINGS = "hold-gf180mcuD.json"
DENSITY_FILL = "density-fill-gf180mcuD.json"


def logged(command, log, *, cwd, env=None):
    with log.open("w") as output:
        result = subprocess.run(command, cwd=cwd, env=env, stdout=output, stderr=subprocess.STDOUT)
    if result.returncode:
        sys.exit(f"{command[0]} exited {result.returncode}. See {log}")


def install(run):
    """The pinned PDK files and RTL, copied into `run`."""
    spec = MANIFEST["gf180mcu_pdk"]
    pdk = (pdk_root() / spec["name"]).resolve()
    if f"open_pdks {spec['open_pdks']}" not in (pdk / "SOURCES").read_text().splitlines():
        sys.exit(f"{pdk}/SOURCES does not identify open_pdks {spec['open_pdks']}")
    run.mkdir(parents=True, exist_ok=True)
    for name, entry in spec["files"].items():
        shutil.copyfile(pdk / entry["path"], run / name)
        pinned(run / name, entry["sha256"])
    fetch("counter", run)


def hold_settings(design):
    """The `hold` settings, timed under the constraints of the checker."""
    settings = json.loads((HERE / "designs" / design / HOLD_SETTINGS).read_text())
    return {"hold": settings | {"constraints": driver.request(design)["metrics"]["sta"]}}


def build(design, work, directory, binaries, extra_settings=None):
    """One run of the chain into `directory`, as `chain.chain` is for SKY130."""
    settings = json.loads((HERE / "designs" / design / SETTINGS).read_text()) | (extra_settings or {})
    run = directory / "build"
    install(run)
    openroad_shim(work)
    pair_log = run / "lef-pair.log"
    logged(
        ["cargo", "test", "--locked", "-p", "ariadne-pnr", "--test", "lef_installed_pair", "--", "--nocapture"],
        pair_log, cwd=REPO,
        env=os.environ | {"ARIADNE_LEF_TECHNOLOGY": str(run / "tech.lef"), "ARIADNE_LEF_CELLS": str(run / "cells.lef")},
    )
    if "ARIADNE PAIR OK" not in pair_log.read_text():
        sys.exit(f"Missing installed LEF pair result in {pair_log}")

    top = settings["floorplan"]["hdl_toplevel"]
    synthesis = f"""
        read_liberty -lib cells.lib
        read_verilog counter.v
        synth -top {top} -flatten -noabc
        dfflibmap -liberty cells.lib
        abc -liberty cells.lib
        clean -purge
        stat -liberty cells.lib
        write_verilog -noattr -noexpr -nohex -nodec netlist.v
    """
    # Keep ABC's temporary files and compiled Liberty cache local to this run.
    logged(["yosys", "-p", synthesis], run / "synth.log", cwd=run, env=os.environ | {"TMPDIR": "."})
    run, made, steps = chain.stages(run, work, binaries, settings["floorplan"], settings, {})
    check_design(run, directory / "submission", work, binaries, top, settings["checker"], made, steps,
                 density_fill=settings.get("density_fill"))
    if "hold" in settings:
        routed = hold.measure(
            "time-route", run, work, chain.LEF, chain.def_name("route"), settings["hold"]["constraints"], steps,
            spef=directory / "submission" / "output.spef",
        )
        hold.write(run / "hold-routed.json", hold.summary(routed))
        made.append("hold-routed.json")
    return run, made, steps


def verify_route(run):
    """Check the reported net names and terminal counts against the powered DEF."""
    _, ports, nets = cts.netlist((run / chain.def_name("power")).read_text())
    for port, net in ports.items():
        if net in nets:
            nets[net].add(("PIN", port))
    required = {name: len(ends) for name, ends in nets.items() if len(ends) >= 2}
    routing = json.loads((run / "route.json").read_text())
    routed = {n["name"]: n["terminals"] for n in routing["nets"]}
    if (routed != required or routing["nets_omitted"] or len(routing["nets"]) != len(required)
            or routing["totals"]["nets"] != len(required)):
        sys.exit(f"route report does not cover the powered DEF's signal terminals: {run}")


def checker_request(top, checker):
    check = driver.request(top)
    check["drc"]["deck"] = checker["deck"]
    check["metrics"]["sta"].update({key: checker[key] for key in ("cell_library", "corner")})
    rule_name = Path(MANIFEST["gf180mcu_pdk"]["files"]["rcx.rules"]["path"]).name
    check["metrics"]["extractor"] = f"OpenRCX of OpenROAD {driver.TOOLS['openroad']}, {rule_name}"
    layers = checker["layer_map"]
    check["stack"].update(
        conductors=[{"name": name, "layer": layer} for name, layer in layers.items() if name.startswith("Metal")],
        vias=[{"name": f"Via{i}", "layer": layers[f"Via{i}"], "between": [f"Metal{i}", f"Metal{i+1}"]}
              for i in range(1, 5)],
        wells=["Nwell", "Pwell"],
    )
    return check


def check_design(run, submission, work, binaries, top, checker, made, steps, *, density_fill=None):
    verify_route(run)
    layers = checker["layer_map"]
    (run / "layer-map.json").write_text(json.dumps(layers, indent=2) + "\n")
    steps["route_gds"], _ = driver.measured(
        "route-gds", [str(binaries / "ariadne-gds"), *place.lef_arguments(chain.LEF),
                      "--def", chain.def_name("route"), "--layer-map", "layer-map.json",
                      "--gds", "route.gds", "--output", "gds.json"], run, work,
    )
    made.extend(["layer-map.json", "route.gds", "gds.json"])

    submission.mkdir()
    for name in (*chain.LEF, "cells.lib"):
        shutil.copyfile(run / name, submission / name)
    (submission / "physical.lib").write_text(
        driver.physical_liberty((run / "cells.lef").read_text(), (run / "cells.lib").read_text())
    )
    shutil.copyfile(HERE / "extract-spef-def.tcl", run / "extract-spef-def.tcl")
    chain.check_routed(
        run, submission, work, binaries, top, made, steps, pdk=MANIFEST["gf180mcu_pdk"]["name"],
        rules=run / "rcx.rules", check_request=checker_request(top, checker), output_dbu_um=0.0005,
        density_fill=density_fill,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True, help="directory for every output")
    parser.add_argument("--bin", type=Path, required=True, help="the directory of the ariadne release binaries")
    parser.add_argument("--hold-repair", action="store_true",
                        help=f"insert delay cells where the placed design fails hold, with {HOLD_SETTINGS}")
    parser.add_argument("--density-fill", action="store_true",
                        help=f"add dummy metal and poly to the submitted GDS, with {DENSITY_FILL}")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    extra = hold_settings("counter") if args.hold_repair else {}
    if args.density_fill:
        extra["density_fill"] = HERE / "designs/counter" / DENSITY_FILL
    chain.run(
        "counter", work, args.bin.resolve(), build=functools.partial(build, extra_settings=extra),
        settings_name=SETTINGS, extra_settings=extra, allow_unverified=True,
    )
