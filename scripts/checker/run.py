#!/usr/bin/env python3
"""Build and check the pinned baselines and compare the engine with OpenROAD.

    run.py baseline DESIGN --work DIR
    run.py check    DESIGN --work DIR --checker PATH
    run.py faults   DESIGN --work DIR --checker PATH
    run.py engine   DESIGN --work DIR --engine PATH [--checker PATH]
    run.py place    DESIGN --work DIR --placer PATH --metrics PATH
    run.py cts      DESIGN --work DIR --cts PATH
    run.py chain    DESIGN --work DIR --bin DIR

`manifest.json` pins the upstream RTL by commit and SHA-256, a design kept in
this repository by SHA-256 alone, the PDK files by SHA-256 and the tools by
version. The results are in `docs/checker-baselines.md` for the baselines,
`docs/sky130-block.md` for both counter routing runs, `docs/placement-serv-sky130.md`
for the placement comparison, `docs/cts-serv-sky130.md` for the clock
trees and `docs/pre-route-serv-sky130.md` for the chain of the engine's own
pre-route commands. The runner uses the standard library and
invokes the tools as programs.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
MANIFEST = json.loads((HERE / "manifest.json").read_text())
TOOLS = MANIFEST["tools"].copy()
# A local installation of the pinned ORFS image can supply the same binary
# and platform files on hosts without a Docker daemon.
ORFS_ROOT = os.environ.get("ARIADNE_ORFS_ROOT")
if ORFS_ROOT:
    for key, value in TOOLS.items():
        if value.startswith("/OpenROAD-flow-scripts/"):
            TOOLS[key] = str(Path(ORFS_ROOT).resolve() / value.removeprefix("/OpenROAD-flow-scripts/"))
THREADS = 2
PLACE_AND_ROUTE = ["klt", "place-and-route", "--backend", "local", "--threads", str(THREADS), "--format", "json"]

# GDSII layer and datatype of each LEF routing and cut layer of sky130.
CONDUCTORS = [("li1", 67), ("met1", 68), ("met2", 69), ("met3", 70), ("met4", 71), ("met5", 72)]
CUTS = ["mcon", "via", "via2", "via3", "via4"]
# The LEF masterslice layers the cells draw their VPB and VNB pins on.
WELLS = ["nwell", "pwell"]


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def pinned(path, digest):
    found = sha256(path)
    if found != digest:
        sys.exit(f"{path}: SHA-256 {found}, the manifest pins {digest}")


def pdk_root():
    return Path(os.environ.get("PDK_ROOT", Path.home() / ".ciel"))


def openroad_shim(work):
    """An `openroad` that runs the pinned image and, when OPENROAD_CHECKER_PEAK
    names a file, appends the container's cgroup peak memory to it. Timing a
    wrapper from outside would measure only the Docker client."""
    shim = work / "bin" / "openroad"
    shim.parent.mkdir(parents=True, exist_ok=True)
    partial = shim.with_name(f"openroad.{os.getpid()}")
    if ORFS_ROOT:
        partial.symlink_to(Path(TOOLS["openroad_binary"]).resolve(strict=True))
        partial.replace(shim)
        return
    mounts = [Path("/tmp")]
    pdk = pdk_root().resolve()
    if pdk.is_dir():
        mounts.append(pdk)
    if not work.is_relative_to("/tmp"):
        mounts.append(work)
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "klt"
    cache.mkdir(parents=True, exist_ok=True)
    mounts.append(cache)
    volumes = " ".join(f"-v '{m}:{m}'" for m in mounts)
    # Replaced by rename, so that a run of the other design never sees half of it.
    partial.write_text(
        f"""#!/usr/bin/env bash
set -euo pipefail
forward=()
while IFS= read -r name; do forward+=(-e "$name"); done < <(compgen -e OPENROAD_ || true)
exec docker run --rm -i --user "$(id -u):$(id -g)" -e HOME=/tmp ${{forward[@]+"${{forward[@]}}"}} \\
    {volumes} -w "$PWD" {TOOLS["openroad_image"]} \\
    sh -c '"$0" "$@"; status=$?
           if [ -n "${{OPENROAD_CHECKER_PEAK:-}}" ]; then cat /sys/fs/cgroup/memory.peak >>"$OPENROAD_CHECKER_PEAK"; fi
           exit $status' {TOOLS["openroad_binary"]} "$@"
"""
    )
    partial.chmod(0o755)
    partial.replace(shim)


def environment(work, peak=None):
    env = dict(os.environ)
    env["PDK"] = MANIFEST["pdk"]["name"]
    env["PDK_ROOT"] = str(pdk_root())
    env["PATH"] = f"{work / 'bin'}{os.pathsep}{env['PATH']}"
    env["TMPDIR"] = "/tmp"
    if peak:
        env["OPENROAD_CHECKER_PEAK"] = str(peak)
    return env


def measured(name, command, cwd, work, allowed=(0,), *, extra_env=None):
    """Run one step, returning its wall time, the peak resident set of its
    largest host process and the peak memory of its OpenROAD containers."""
    logs = cwd / "logs"
    logs.mkdir(exist_ok=True)
    peak = logs / f"{name}.openroad-peak"
    peak.unlink(missing_ok=True)
    times = logs / f"{name}.time"
    with open(logs / f"{name}.out", "wb") as out, open(logs / f"{name}.err", "wb") as err:
        status = subprocess.run(
            ["time", "-f", "%e %M", "-o", str(times), *command],
            cwd=cwd,
            env=environment(work, peak) | (extra_env or {}),
            stdout=out,
            stderr=err,
        ).returncode
    if status not in allowed:
        sys.exit(f"{name} exited {status}; see {logs}/{name}.out and .err")
    seconds, kib = times.read_text().split()[-2:]
    step = {"seconds": float(seconds), "host_peak_mib": round(int(kib) / 1024)}
    if peak.exists():
        step["openroad_container_peak_mib"] = round(
            max(int(v) for v in peak.read_text().split()) / 2**20
        )
    print(name, step, flush=True)
    return step, (logs / f"{name}.out").read_text()


def measured_openroad(name, script, cwd, work, *, extra_env=None):
    return measured(name, ["openroad", "-no_init", "-exit", script], cwd, work, extra_env=extra_env)


def fetch(design, directory):
    """Bring the design's pinned files into `directory`: downloaded from its
    repository at its commit, or copied from `committed` under this directory
    when the repository is this one."""
    spec = MANIFEST["designs"][design]
    repository = spec.get("repository", "").replace("github.com", "raw.githubusercontent.com")
    directory.mkdir(parents=True, exist_ok=True)
    for name, digest in spec["files"].items():
        target = directory / Path(name).name
        if not target.exists():
            if repository:
                urllib.request.urlretrieve(f"{repository}/{spec['commit']}/{name}", target)
            else:
                shutil.copyfile(HERE / spec["committed"] / name, target)
        pinned(target, digest)


def physical_liberty(lef, liberty):
    """A Liberty library of the LEF macros that have supply pins alone and that
    the PDK's Liberty leaves out (fillers and well taps), so that the checker
    can tell they hold no logic."""
    described = set(re.findall(r'\bcell\s*\(\s*"?([^()"\s]+)"?\s*\)', liberty))
    cells = []
    for name, body in re.findall(r"^MACRO (\S+)\n(.*?)^END \1\s*$", lef, re.M | re.S):
        uses = [
            re.search(r"USE (\w+)", pin)
            for _, pin in re.findall(r"^\s*PIN (\S+)\n(.*?)^\s*END \1\s*$", body, re.M | re.S)
        ]
        if name not in described and all(u and u[1] in ("POWER", "GROUND") for u in uses):
            cells.append(f'  cell ("{name}") {{ }}\n')
    return "library (physical_only) {\n" + "".join(cells) + "}\n"


def request(top):
    conductors = [{"name": name, "layer": [layer, 20]} for name, layer in CONDUCTORS]
    vias = [
        {"name": cut, "layer": [CONDUCTORS[i][1], 44], "between": [CONDUCTORS[i][0], CONDUCTORS[i + 1][0]]}
        for i, cut in enumerate(CUTS)
    ]
    return {
        "schema": "ariadne-pnr/check-request/1",
        "top": top,
        "inputs": {
            "netlist": "input.v",
            "def": "floorplan.def",
            "lef": ["tech.lef", "cells.lef"],
            "liberty": ["cells.lib", "physical.lib"],
        },
        "submission": {"def": "routed.def", "netlist": "output.v", "gds": "output.gds", "spef": "output.spef"},
        "tools": {
            "yosys": {"version": TOOLS["yosys"], "timeout_s": 1800},
            "klt": {"version": TOOLS["klt"]},
            "openroad": {"version": TOOLS["openroad"], "timeout_s": 1800},
        },
        "equiv": {"timeout_s": 1800},
        "drc": {"deck": "sky130", "top": top, "timeout_s": 1800},
        "stack": {"conductors": conductors, "vias": vias, "wells": WELLS, "top": top, "timeout_s": 1800},
        "metrics": {
            "extractor": f"OpenRCX of OpenROAD {TOOLS['openroad']}, sky130hd rcx_patterns.rules",
            "sta": {
                "cell_library": "sky130_fd_sc_hd",
                "corner": "tt_025C_1v80",
                "clock_port": "clk",
                "clock_period_ns": 20.0,
                "input_delay_ns": 0.0,
                "output_delay_ns": 0.0,
                "propagated_clock": True,
                "activity": 0.1,
                "duty": 0.5,
            },
        },
    }


def only(pattern, directory):
    found = sorted(directory.glob(pattern), key=lambda p: p.stat().st_mtime)
    if not found:
        sys.exit(f"no {pattern} under {directory}")
    return found[-1]


def prepare(design, work, directory):
    """The files every step reads: the pinned RTL, the PDK files copied into
    the submission directory outside the repository, `physical.lib`, the
    requests and the scripts. Returns the build and submission directories."""
    spec = MANIFEST["designs"][design]
    run = directory / "build"
    fetch(design, run)
    submission = directory / "submission"
    submission.mkdir(parents=True, exist_ok=True)
    openroad_shim(work)

    pdk = pdk_root() / MANIFEST["pdk"]["name"]
    for name, entry in MANIFEST["pdk"]["files"].items():
        shutil.copyfile(pdk / entry["path"], submission / name)
        pinned(submission / name, entry["sha256"])
    (submission / "physical.lib").write_text(
        physical_liberty((submission / "cells.lef").read_text(), (submission / "cells.lib").read_text())
    )
    for name in ("synth.json", "floorplan.json", "place-and-route.json"):
        shutil.copyfile(HERE / "designs" / design / name, run / name)
    for name in ("place-pins.tcl", "extract-spef.tcl", "extract-spef-def.tcl", "import-def.tcl"):
        shutil.copyfile(HERE / name, run / name)
    return run, submission


def synthesize(run, submission, work, steps):
    """`klt synthesize` on the request, then a Yosys `flatten` to one module
    the checker reads. Records the two steps and returns the synthesis report."""
    shutil.rmtree(run / ".klt", ignore_errors=True)
    spec = json.loads((run / "synth.json").read_text())
    top = spec["hdl_toplevel"]
    steps["synthesize"], out = measured(
        "synthesize", ["klt", "synthesize", "synth.json", "--format", "json"], run, work
    )
    synthesized = json.loads(out)
    shutil.copyfile(only(f".klt/synthesize/*/{top}_synth.v", run), run / "synth.v")
    # klt synthesize keeps the module hierarchy; the checker reads one module.
    (run / "flatten.ys").write_text(
        f"read_liberty -lib {submission / 'cells.lib'}\nread_verilog synth.v\n"
        f"hierarchy -check -top {top}\nflatten\nopt_clean -purge\n"
        "write_verilog -noattr -noexpr -nohex -nodec netlist.v\n"
    )
    steps["flatten"], _ = measured("flatten", ["yosys", "-q", "-s", "flatten.ys"], run, work)
    return synthesized


def floorplan(design, work, directory):
    """The four steps to the reference floorplan DEF: synthesize, flatten,
    `klt place-and-route` to the floorplan stage and `place-pins.tcl`. Returns
    the build directory, the steps with their measurements and the synthesis
    report."""
    run, submission = prepare(design, work, directory)
    steps = {}
    synthesized = synthesize(run, submission, work, steps)
    top = MANIFEST["designs"][design]["top"]
    # `klt place-and-route` to the floorplan stage, then `place-pins.tcl` on
    # its checkpoint: `floorplan.def`, with every port placed.
    steps["floorplan"], _ = measured("floorplan", [*PLACE_AND_ROUTE, "floorplan.json"], run, work)
    steps["place_pins"], _ = measured_openroad(
        "place_pins", "place-pins.tcl", run, work,
        extra_env={
            "OPENROAD_CHECKER_DB": str(run / f".klt/place-and-route/{top}_floorplan.odb"),
            "OPENROAD_CHECKER_OUT": str(run / "floorplan.def"),
        },
    )
    return run, steps, synthesized


def baseline(design, work):
    spec = MANIFEST["designs"][design]
    top = spec["top"]
    run, steps, synthesized = floorplan(design, work, work / design)
    submission = work / design / "submission"
    shutil.rmtree(run / ".klt/place-and-route")
    steps["place_and_route"], out = measured(
        "place_and_route", [*PLACE_AND_ROUTE, "place-and-route.json"], run, work
    )
    routed = json.loads(out)
    os.environ["OPENROAD_CHECKER_DB"] = str(run / f".klt/place-and-route/{top}_route.odb")
    os.environ["OPENROAD_CHECKER_OUT"] = str(run / "rcx.spef")
    os.environ["OPENROAD_CHECKER_RULES"] = TOOLS["rcx_rules"]
    steps["extract_spef"], _ = measured_openroad("extract_spef", "extract-spef.tcl", run, work)

    for name, source in (
        ("input.v", run / "netlist.v"),
        ("floorplan.def", run / "floorplan.def"),
        ("routed.def", Path(routed["def_path"])),
        ("output.v", Path(routed["verilog_path"])),
        ("output.gds", Path(routed["gds_path"])),
        ("output.spef", run / "rcx.spef"),
    ):
        shutil.copyfile(source, submission / name)
    (submission / "request.json").write_text(json.dumps(request(top), indent=2) + "\n")
    summary = {
        "synthesized_cells": synthesized["instance_count"],
        "synthesized_flip_flops": sum(
            n for cell, n in synthesized["instance_counts_by_type"].items() if re.search(r"__\w*df", cell)
        ),
        "route_drc_violations": routed.get("route_drc_violation_count"),
        "steps": steps,
        "sha256": {p.name: sha256(p) for p in sorted(submission.iterdir())},
    }
    (work / design / "baseline.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


def verdict(name, directory, checker, work, *, pdk=None):
    """Run the checker on `directory`, returning its measurement and report."""
    step, out = measured(
        name, [str(checker), "request.json"], directory, work, allowed=(0, 1, 3),
        extra_env={"PDK": pdk} if pdk else None,
    )
    return step, out


def statuses(report):
    return {
        gate["name"]: (
            gate["status"],
            sorted({f["code"] for c in gate["checks"] for f in c["findings"]}),
        )
        for gate in report["gates"]
    }


def check(design, work, checker):
    submission = work / design / "submission"
    openroad_shim(work)
    first, one = verdict("check-1", submission, checker, work)
    second, two = verdict("check-2", submission, checker, work)
    report = json.loads(one)
    summary = {
        "verdict": report["verdict"],
        "identical": one == two,
        "runs": [first, second],
        "gates": statuses(report),
        "metrics": [
            {k: m.get(k) for k in ("name", "status", "value", "reason")} for m in report["metrics"]
        ],
    }
    (submission / "report.json").write_text(one)
    (work / design / "check.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    if one != two:
        sys.exit("two runs of one request gave different reports")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=["baseline", "check", "faults", "engine", "place", "cts", "chain"])
    parser.add_argument("design", choices=sorted(MANIFEST["designs"]))
    parser.add_argument("--work", type=Path, required=True, help="directory for every output")
    parser.add_argument("--checker", type=Path, help="the ariadne-check binary")
    parser.add_argument("--engine", type=Path, help="the place_route example binary")
    parser.add_argument("--placer", type=Path, help="the ariadne-place binary, a release build")
    parser.add_argument("--metrics", type=Path, help="the ariadne-metrics binary")
    parser.add_argument("--cts", type=Path, help="the ariadne-cts binary")
    parser.add_argument("--bin", type=Path, help="the directory of the ariadne binaries, a release build")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if args.command == "baseline":
        return baseline(args.design, work)
    if args.command == "engine":
        if not args.engine:
            parser.error("engine needs --engine")
        return engine(args.design, work, args.engine, args.checker)
    if args.command == "place":
        if not (args.placer and args.metrics):
            parser.error("place needs --placer and --metrics")
        import place

        return place.run(args.design, work, args.placer.resolve(), args.metrics.resolve())
    if args.command == "cts":
        if not args.cts:
            parser.error("cts needs --cts")
        import cts

        return cts.run(args.design, work, args.cts.resolve())
    if args.command == "chain":
        if not args.bin:
            parser.error("chain needs --bin")
        import chain

        return chain.run(args.design, work, args.bin.resolve())
    if not args.checker:
        parser.error(f"{args.command} needs --checker")
    checker = args.checker.resolve()
    if args.command == "check":
        return check(args.design, work, checker)
    import faults

    return faults.run(args.design, work, checker)


def engine(design, work, engine_binary, checker):
    """Run each attempt in a fresh directory and publish its completed outcome."""
    runs = work / design / "engine-runs"
    runs.mkdir(parents=True, exist_ok=True)
    attempt = Path(tempfile.mkdtemp(prefix="attempt-", dir=runs))
    summary = engine_attempt(design, work, attempt, engine_binary, checker)
    summary["run_directory"] = str(attempt.relative_to(work / design))
    result = json.dumps(summary, indent=2) + "\n"
    # Readers see one complete result, even when attempts overlap.
    pending = attempt / "engine.json.tmp"
    pending.write_text(result)
    pending.replace(work / design / "engine.json")
    print(result, end="")


def engine_attempt(design, work, attempt, engine_binary, checker):
    spec = MANIFEST["designs"][design]
    top = spec["top"]
    run, steps, synthesized = floorplan(design, work, attempt)
    submission = attempt / "submission"
    engine_binary = engine_binary.resolve()

    command = [
        str(engine_binary),
        "--technology",
        str(submission / "tech.lef"),
        "--cells",
        str(submission / "cells.lef"),
        "--def",
        str(run / "floorplan.def"),
        "--placed",
        str(run / "placed.def"),
        "--routed",
        str(run / "routed.def"),
        "--place-report",
        str(run / "place.json"),
        "--route-report",
        str(run / "route.json"),
    ]
    logs = run / "logs"
    logs.mkdir(exist_ok=True)
    with open(logs / "engine.out", "wb") as out, open(logs / "engine.err", "wb") as err:
        status = subprocess.run(command, cwd=run, env=environment(work), stdout=out, stderr=err).returncode
    steps["engine"] = {"exit": status}
    summary = {
        "design": design,
        "top": top,
        "synthesized_cells": synthesized["instance_count"],
        "steps": steps,
        "engine_exit": status,
    }
    if status != 0:
        error = (logs / "engine.err").read_text(errors="replace")
        stage = re.match(r"place_route: (place|route): ", error)
        if status == 1 and stage and f"\n{stage[1]} (Debug): " in error:
            summary.update(outcome="stopped", stage=stage[1], error=error.strip().splitlines())
            return summary
        sys.exit(f"the engine exited {status}; see {logs}/engine.err")

    summary["outcome"] = "routed"
    placement = json.loads((run / "place.json").read_text())
    routing = json.loads((run / "route.json").read_text())
    summary["placement"] = {k: v for k, v in placement.items() if k != "records"}
    summary["routing"] = {k: v for k, v in routing.items() if k not in ("nets", "detailed", "coarse")}
    summary["merge"] = checker_submission(
        run, submission, work, top, reference=run / "floorplan.def", routed=run / "routed.def",
        netlist=run / "netlist.v", steps=steps,
    )

    # Record diagnostics from reading the routed DEF back into OpenROAD.
    os.environ["OPENROAD_CHECKER_TECH_LEF"] = str(submission / "tech.lef")
    os.environ["OPENROAD_CHECKER_CELL_LEF"] = str(submission / "cells.lef")
    os.environ["OPENROAD_CHECKER_DEF"] = str(run / "routed.def")
    with open(logs / "import.out", "wb") as out, open(logs / "import.err", "wb") as err:
        status = subprocess.run(
            ["openroad", "-no_init", "-exit", "import-def.tcl"], cwd=run, env=environment(work), stdout=out, stderr=err
        ).returncode
    text = (logs / "import.out").read_text() + (logs / "import.err").read_text()
    summary["openroad_import"] = {
        "exit": status,
        "diagnostic_lines": [line for line in text.splitlines() if "[WARNING" in line or "[ERROR" in line],
    }

    if checker:
        checker = checker.resolve()
        first, one = verdict("engine-check-1", submission, checker, work)
        second, two = verdict("engine-check-2", submission, checker, work)
        report = json.loads(one)
        summary["check"] = {
            "verdict": report["verdict"],
            "identical": one == two,
            "gates": statuses(report),
            "metrics": [
                {k: m.get(k) for k in ("name", "status", "value", "reason")} for m in report["metrics"]
            ],
        }
        (submission / "report.json").write_text(one)
    return summary


def checker_submission(run, submission, work, top, *, reference, routed, netlist, steps,
                       check_request=None, pdk=None, rules=None, output_dbu_um=None):
    """Assemble the checker inputs from an engine result. The reference DEF
    places the input ports, and the output netlist describes the final cells."""
    for name, source in (
        ("input.v", run / "netlist.v"),
        ("floorplan.def", reference),
        ("routed.def", routed),
        ("output.v", netlist),
    ):
        shutil.copyfile(source, submission / name)

    # KLayout also loads LEFs beside the DEF. Give the merger a directory
    # containing only the DEF so that the request supplies the library once.
    merge_dir = run / "merge"
    merge_dir.mkdir()
    shutil.copyfile(routed, merge_dir / "routed.def")
    logs = run / "logs"
    merge = merge_dir / "merge.json"
    check_request = check_request or request(top)
    sta = check_request["metrics"]["sta"]
    merge.write_text(
        json.dumps(
            {
                "schema": "klt.place-and-route.request/1",
                "engine": "openroad",
                "hdl_toplevel": top,
                "pdk": {key: sta[key] for key in ("cell_library", "corner")},
                **({"output_dbu_um": output_dbu_um} if output_dbu_um else {}),
            }
        )
    )
    with open(logs / "merge.out", "wb") as out, open(logs / "merge.err", "wb") as err:
        status = subprocess.run(
            ["klt", "place-and-route", "--format", "json", "merge.json", "--from-def", "routed.def"],
            cwd=merge_dir,
            env=environment(work) | ({"PDK": pdk} if pdk else {}),
            stdout=out,
            stderr=err,
        ).returncode
    if status:
        sys.exit(f"the DEF to GDS merge exited {status}; see {logs}/merge.out and .err")
    merged = json.loads((logs / "merge.out").read_text())
    shutil.copyfile(Path(merged["gds_path"]), submission / "output.gds")
    repairs = {k: merged.get(k) for k in ("from_def", "min_area_repair", "via_pad_trim", "power_stack_repair")}

    steps["extract_spef"], _ = measured_openroad(
        "extract_spef", "extract-spef-def.tcl", run, work,
        extra_env={
            "OPENROAD_CHECKER_TECH_LEF": str(submission / "tech.lef"),
            "OPENROAD_CHECKER_CELL_LEF": str(submission / "cells.lef"),
            "OPENROAD_CHECKER_DEF": str(routed),
            "OPENROAD_CHECKER_RULES": str(rules or TOOLS["rcx_rules"]),
            "OPENROAD_CHECKER_OUT": str(run / "rcx.spef"),
        },
    )
    shutil.copyfile(run / "rcx.spef", submission / "output.spef")
    (submission / "request.json").write_text(json.dumps(check_request, indent=2) + "\n")
    return repairs


if __name__ == "__main__":
    main()
