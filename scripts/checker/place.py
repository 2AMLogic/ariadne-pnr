"""Places the reference floorplan DEF of a checker baseline with the engine
and with OpenROAD, holds both placements to OpenROAD `check_placement`, and
measures both with `ariadne-metrics`. `docs/placement-serv-sky130.md`
records the results. Run by `run.py place`."""

import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import run as driver

HERE = Path(__file__).resolve().parent
LEF = ("tech.lef", "cells.lef")
# The figures of the Placement Analysis OpenROAD prints after legalization.
REPORTED = {
    "original_hpwl_um": r"original HPWL\s+([\d.]+) u",
    "legalized_hpwl_um": r"legalized HPWL\s+([\d.]+) u",
    "total_displacement_um": r"total displacement\s+([\d.]+) u",
    "average_displacement_um": r"average displacement\s+([\d.]+) u",
    "max_displacement_um": r"max displacement\s+([\d.]+) u",
}


def def_count(text, section):
    """The record count a DEF section declares."""
    return int(re.search(rf"^{section} (\d+) ;$", text, re.M)[1])


def check_verdict(log):
    """What `check-placement.tcl` concluded and each check that failed."""
    return {
        "verdict": "passed" if "ARIADNE CHECK_PLACEMENT passed" in log else "failed",
        "failed_checks": [
            {"code": code, "check": check, "count": int(count)}
            for code, check, count in re.findall(
                r"^\[WARNING (DPL-\d+)\] (.+?) check failed \((\d+)\)\.$", log, re.M
            )
        ],
    }


def openroad_times(log):
    """The wall times `place.tcl` printed, and what OpenROAD reported."""
    match = re.search(r"^ARIADNE PLACE global_s (\S+) detailed_s (\S+)$", log, re.M)
    if not match:
        sys.exit("place.tcl printed no ARIADNE PLACE line")
    figures = {"global_s": float(match[1]), "detailed_s": float(match[2])}
    for name, pattern in REPORTED.items():
        if found := re.search(rf"^{pattern}$", log, re.M):
            figures[name] = float(found[1])
    if found := re.search(r"Placement target density:\s+([\d.]+)", log):
        figures["target_density"] = float(found[1])
    if found := re.search(r"Global placement finished at iteration (\d+)", log):
        figures["iterations"] = int(found[1])
    # The last row of the global iteration table, whose HPWL column is in e
    # notation; the legalizer's table below it has an integer there.
    rows = re.findall(r"^\s*\d+ \|\s+([\d.]+) \|\s+[\d.]+e[+-]\d+ \|", log, re.M)
    if rows:
        figures["final_overflow"] = float(rows[-1])
    return figures


def lef_arguments(lef):
    """The LEF pair as `--lef` flags, the technology LEF first."""
    return [part for path in lef for part in ("--lef", str(path))]


def version(work, *command):
    """The first line a tool prints for its version, run in the step environment."""
    try:
        return (
            subprocess.run(
                command, capture_output=True, text=True, check=True, env=driver.environment(work)
            )
            .stdout.strip()
            .splitlines()[0]
        )
    except (OSError, subprocess.CalledProcessError, IndexError) as error:
        return f"unavailable: {error}"


def place_engine(placer, lef, floorplan, directory, out, work, name, options=()):
    """Run ariadne-place once and read its verified placement report."""
    directory.mkdir()
    step, _ = driver.measured(
        name,
        [
            str(placer),
            *lef_arguments(lef),
            "--def",
            str(floorplan),
            "--def-out",
            str(directory / "placed.def"),
            "--global-def-out",
            str(directory / "global.def"),
            "--output",
            str(directory / "telemetry.json"),
            *options,
        ],
        out,
        work,
    )
    report = json.loads((directory / "telemetry.json").read_text())
    fields = ("movable", "stop", "iterations", "final_overflow", "final_hpwl", "legalization", "verification")
    if "detailed_placement" in report:
        fields += ("detailed_placement",)
    return {"elapsed_s": step["seconds"], **{key: report[key] for key in fields}}


def measure(metrics, lef, directory, out, work, name):
    """`ariadne-metrics` on the placement, against its global positions."""
    driver.measured(
        name,
        [
            str(metrics),
            *lef_arguments(lef),
            "--def",
            str(directory / "placed.def"),
            "--reference",
            str(directory / "global.def"),
            "--output",
            str(directory / "metrics.json"),
        ],
        out,
        work,
    )
    report = json.loads((directory / "metrics.json").read_text())
    return {
        "total_hpwl_dbu": report["wirelength"]["total_hpwl"],
        "total_steiner_dbu": report["wirelength"]["total_steiner"],
        "displacement_dbu": report["displacement"],
    }


def run(design, work, placer, metrics):
    """One attempt in a fresh directory, so that neither a failed attempt nor
    an overlapping one touches the baseline or an earlier placement. Publishes
    `<work>/<design>/placement.json` once both placements pass."""
    runs = work / design / "placement-runs"
    runs.mkdir(parents=True, exist_ok=True)
    attempt = Path(tempfile.mkdtemp(prefix="attempt-", dir=runs))
    build, _, _ = driver.floorplan(design, work, attempt)
    submission = attempt / "submission"
    out = attempt / "placement"
    out.mkdir()
    for name in ("place.tcl", "check-placement.tcl"):
        shutil.copyfile(HERE / name, out / name)
    lef = [submission / name for name in LEF]
    floorplan = build / "floorplan.def"
    text = floorplan.read_text()

    summary = {
        "design": design,
        "top": driver.MANIFEST["designs"][design]["top"],
        "versions": {
            "klt": version(work, "klt", "--version"),
            "yosys": version(work, "yosys", "-V"),
            "openroad": version(work, "openroad", "-version"),
            "rustc": version(work, "rustc", "--version"),
        },
        "floorplan": {
            "sha256": driver.sha256(floorplan),
            "components": def_count(text, "COMPONENTS"),
            "pins": def_count(text, "PINS"),
            "nets": def_count(text, "NETS"),
            "rows": len(re.findall(r"^ROW ", text, re.M)),
        },
    }

    engine = out / "engine"
    first = place_engine(placer, lef, floorplan, engine, out, work, "place-engine")
    second = place_engine(placer, lef, floorplan, out / "engine-repeat", out, work, "place-engine-repeat")
    identical = (engine / "placed.def").read_bytes() == (out / "engine-repeat" / "placed.def").read_bytes()
    summary["engine"] = {
        "sha256": driver.sha256(engine / "placed.def"),
        "repeat_identical": identical,
        "repeat_elapsed_s": second["elapsed_s"],
        "summary": first,
    }
    if not identical:
        sys.exit("two runs of ariadne-place wrote different DEF files")

    # The same run with the detailed placement pass, twice like the other.
    detailed = out / "engine-detailed"
    flags = ["--detailed-placement"]
    first = place_engine(placer, lef, floorplan, detailed, out, work, "place-detailed", flags)
    place_engine(placer, lef, floorplan, out / "engine-detailed-repeat", out, work, "place-detailed-repeat", flags)
    identical = (detailed / "placed.def").read_bytes() == (out / "engine-detailed-repeat" / "placed.def").read_bytes()
    summary["detailed"] = {
        "sha256": driver.sha256(detailed / "placed.def"),
        "repeat_identical": identical,
        "summary": first,
    }
    if not identical:
        sys.exit("two runs of ariadne-place --detailed-placement wrote different DEF files")

    openroad = out / "openroad"
    openroad.mkdir()
    lef_env = {"OPENROAD_CHECKER_LEF": " ".join(str(path) for path in lef)}
    _, log = driver.measured(
        "place-openroad", ["openroad", "-no_init", "-exit", "place.tcl"], out, work,
        extra_env=lef_env | {
            "OPENROAD_CHECKER_DEF": str(floorplan),
            "OPENROAD_CHECKER_GLOBAL": str(openroad / "global.def"),
            "OPENROAD_CHECKER_OUT": str(openroad / "placed.def"),
        },
    )
    summary["openroad"] = {"sha256": driver.sha256(openroad / "placed.def"), "reported": openroad_times(log)}

    for name, directory in (("engine", engine), ("detailed", detailed), ("openroad", openroad)):
        placed = directory / "placed.def"
        components = def_count(placed.read_text(), "COMPONENTS")
        expected = summary["floorplan"]["components"]
        if components != expected:
            sys.exit(f"{placed} declares {components} components, floorplan has {expected}")
        _, log = driver.measured(
            f"check-{name}", ["openroad", "-no_init", "-exit", "check-placement.tcl"], out, work,
            extra_env=lef_env | {"OPENROAD_CHECKER_DEF": str(placed)},
        )
        summary[name]["check_placement"] = check_verdict(log)
        summary[name]["metrics"] = measure(metrics, lef, directory, out, work, f"metrics-{name}")

    summary["run_directory"] = str(attempt.relative_to(work / design))
    result = json.dumps(summary, indent=2) + "\n"
    (out / "placement.json").write_text(result)
    print(result, end="")
    failed = [
        name
        for name in ("engine", "detailed", "openroad")
        if summary[name]["check_placement"]["verdict"] != "passed"
    ]
    if failed:
        sys.exit(
            f"check_placement found violations in the {', '.join(failed)} placement; "
            f"see {out}/logs"
        )
    # Readers see one complete result, even when attempts overlap.
    pending = attempt / "placement.json.tmp"
    pending.write_text(result)
    pending.replace(work / design / "placement.json")
