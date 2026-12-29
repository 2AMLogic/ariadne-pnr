"""Map the committed counter to GF180MCU, place it and check the DEF with OpenROAD."""

import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from run import HERE, MANIFEST, fetch, pdk_root, pinned

REPO = HERE.parent.parent


def logged(command, log, *, cwd, env=None):
    with log.open("w") as output:
        result = subprocess.run(command, cwd=cwd, env=env, stdout=output, stderr=subprocess.STDOUT)
    if result.returncode:
        sys.exit(f"{command[0]} exited {result.returncode}. See {log}")


def stage(run, binary, *arguments):
    subprocess.run(
        ["cargo", "run", "--locked", "--release", "--manifest-path", REPO / "Cargo.toml",
         "--bin", binary, "--", "--lef", "tech.lef", "--lef", "cells.lef", *arguments],
        cwd=run, check=True,
    )


def place_counter(work):
    work.mkdir(parents=True, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="counter-gf180mcuD-", dir=work.resolve()))
    print(f"Run directory: {run}", flush=True)
    spec = MANIFEST["gf180mcu_pdk"]
    pdk = (pdk_root() / spec["name"]).resolve()
    if f"open_pdks {spec['open_pdks']}" not in (pdk / "SOURCES").read_text().splitlines():
        sys.exit(f"{pdk}/SOURCES does not identify open_pdks {spec['open_pdks']}")
    for name, entry in spec["files"].items():
        source = pdk / entry["path"]
        pinned(source, entry["sha256"])
        (run / name).symlink_to(source)
    fetch("counter", run)

    pair_log = run / "lef-pair.log"
    logged(
        ["cargo", "test", "--locked", "-p", "ariadne-pnr", "--test", "lef_installed_pair", "--", "--nocapture"],
        pair_log, cwd=REPO,
        env=os.environ | {"ARIADNE_LEF_TECHNOLOGY": str(run / "tech.lef"), "ARIADNE_LEF_CELLS": str(run / "cells.lef")},
    )
    if "ARIADNE PAIR OK" not in pair_log.read_text():
        sys.exit(f"Missing installed LEF pair result in {pair_log}")

    synthesis = """
        read_liberty -lib cells.lib
        read_verilog counter.v
        synth -top counter -flatten -noabc
        dfflibmap -liberty cells.lib
        abc -liberty cells.lib
        clean -purge
        stat -liberty cells.lib
        write_verilog -noattr -noexpr -nohex -nodec netlist.v
    """
    # Keep ABC's temporary files and compiled Liberty cache local to this run.
    logged(["yosys", "-p", synthesis], run / "synth.log", cwd=run, env=os.environ | {"TMPDIR": "."})
    stage(run, "ariadne-init-floorplan", "--netlist", "netlist.v", "--top", "counter",
          "--site", "GF018hv5v_mcu_sc7", "--utilization", "40", "--core-margin", "5",
          "--def-out", "floorplan.def", "--output", "floorplan.json")
    stage(run, "ariadne-place-pins", "--def", "floorplan.def", "--hor-layer", "Metal1",
          "--ver-layer", "Metal2", "--def-out", "pinned.def", "--output", "pins.json")
    stage(run, "ariadne-place", "--def", "pinned.def", "--def-out", "placed.def", "--output", "place.json")

    oracle_log = run / "openroad.log"
    logged(
        ["openroad", "-no_init", "-exit", HERE / "check-placement.tcl"], oracle_log, cwd=run,
        env=os.environ | {"OPENROAD_CHECKER_LEF": "tech.lef cells.lef", "OPENROAD_CHECKER_DEF": "placed.def"},
    )
    lines = oracle_log.read_text().splitlines()
    if any("[ERROR" in line for line in lines) or "ARIADNE CHECK_PLACEMENT passed" not in lines:
        sys.exit(f"OpenROAD placement check failed. See {oracle_log}")
    print(f"ARIADNE CHECK_PLACEMENT passed ({run / 'placed.def'})")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True, help="parent for a fresh run directory")
    place_counter(parser.parse_args().work)
