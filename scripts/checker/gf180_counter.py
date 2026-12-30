"""Run the engine's pre-route chain on the committed counter mapped to
GF180MCU and hold it to OpenROAD and `klt equiv`, as `chain.py` does for
SKY130. `docs/counter-gf180mcu.md` records the results."""

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import chain
from run import HERE, MANIFEST, fetch, openroad_shim, pdk_root, pinned

REPO = HERE.parent.parent
SETTINGS = "chain-gf180mcuD.json"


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


def build(design, work, directory, binaries):
    """One run of the chain into `directory`, as `chain.chain` is for SKY130."""
    settings = json.loads((HERE / "designs" / design / SETTINGS).read_text())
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
    return chain.stages(run, work, binaries, settings["floorplan"], settings, {})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True, help="directory for every output")
    parser.add_argument("--bin", type=Path, required=True, help="the directory of the ariadne release binaries")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    chain.run("counter", work, args.bin.resolve(), build=build, settings_name=SETTINGS)
