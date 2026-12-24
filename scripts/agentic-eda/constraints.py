#!/usr/bin/env python3
"""Rewrite a flow constraints file so that its clock has another period.

Table 3 of the Agentic-EDA paper states the period each layout was timed at.
The pinned flow's constraints files carry other periods for several designs
and the authors' files are not released, so score.py rewrites a copy of the
flow's file before OpenROAD reads it. The flow's own file is never touched.
These functions run on the host on text exported from the container.

Two rewrites exist, and a score records which one it used:

  period   the clock period alone is replaced; every delay and latency the
           file states as a number stays as the flow has it
  scaled   the period is replaced and the numbers the file states for clock
           latency, I/O delays and delay limits are multiplied by the same
           ratio, which is what the files that derive them from the period do

Only two spellings of the period are accepted: a number in `create_clock
-period`, and a variable named `clk_period` that every `create_clock` in the
file uses. Anything else is refused, never guessed.
"""

import re

NUMBER = r"[0-9]+(?:\.[0-9]+)?"
CREATE_CLOCK = re.compile(r"^(\s*create_clock\b[^#\n]*?\s-period\s+)(%s)(.*)$" % NUMBER)
WAVEFORM = re.compile(r"^(\s+-waveform\s+\{\s*0\s+)(%s)(\s*\}(.*)|)$" % NUMBER)
PERIOD_VARIABLE = re.compile(r"^(\s*set\s+clk_period\s+)(%s)(\s*(?:#.*)?)$" % NUMBER)
USES_VARIABLE = re.compile(r"^\s*create_clock\b[^#\n]*?\s-period\s+\$clk_period\b")
STATED_DELAY = re.compile(
    r"^(\s*set_(?:clock_latency|input_delay|output_delay|max_delay|min_delay)\b[^#\n]*?\s)(%s)(\s+\[.*)$"
    % NUMBER
)
SOURCE = re.compile(r"^\s*source\s+\$::env\(PLATFORM_DIR\)/(\S+)\s*$")


class Refused(Exception):
    """The file does not state its period in an accepted form."""


def clock_period(text):
    """The period in the file's own time unit, or None when it is not stated."""
    for line in text.splitlines():
        match = CREATE_CLOCK.match(line)
        if match:
            return float(match.group(2))
    for line in text.splitlines():
        match = PERIOD_VARIABLE.match(line)
        if match:
            return float(match.group(2))
    return None


def _fmt(value):
    text = "%.10g" % value
    return text


def _rewrite(text, period, scale):
    """Replace the period, and with `scale` also every stated delay."""
    changes = {"create_clock": 0, "clk_period": 0, "delays": 0}
    out = []
    seen_clock = False
    seen_variable = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("#") or not stripped:
            out.append(line)
            continue
        if CREATE_CLOCK.match(line):
            old = CREATE_CLOCK.match(line)
            tail = old.group(3)
            wave = WAVEFORM.match(tail)
            if wave:
                if abs(float(wave.group(2)) - float(old.group(2)) / 2.0) > 1e-9:
                    raise Refused(
                        "create_clock states a waveform that is not half the period"
                    )
                tail = wave.group(1) + _fmt(period / 2.0) + (wave.group(3) or "")
            elif "-waveform" in tail:
                raise Refused("create_clock states a waveform in no accepted form")
            out.append(old.group(1) + _fmt(period) + tail)
            changes["create_clock"] += 1
            seen_clock = True
            continue
        if PERIOD_VARIABLE.match(line):
            new = PERIOD_VARIABLE.sub(
                lambda m: m.group(1) + _fmt(period) + m.group(3), line
            )
            out.append(new)
            changes["clk_period"] += 1
            seen_variable = True
            continue
        if USES_VARIABLE.match(line):
            out.append(line)
            continue
        if re.match(r"^\s*create_clock\b", line):
            raise Refused(
                "a create_clock line states no period in an accepted form: %s"
                % stripped
            )
        if scale is not None and STATED_DELAY.match(line):
            new = STATED_DELAY.sub(
                lambda m: m.group(1) + _fmt(float(m.group(2)) * scale) + m.group(3),
                line,
            )
            if new != line:
                changes["delays"] += 1
            out.append(new)
            continue
        out.append(line)
    if seen_clock and seen_variable:
        raise Refused(
            "the file states the period twice: in create_clock and in clk_period"
        )
    if seen_variable:
        for line in text.splitlines():
            if re.match(r"^\s*create_clock\b", line) and not USES_VARIABLE.match(line):
                raise Refused("a create_clock line does not use $clk_period")
    if not seen_clock and not seen_variable:
        raise Refused("the file states no clock period")
    return "\n".join(out) + ("\n" if text.endswith("\n") else ""), changes


def retarget(text, period):
    """Constraint files for `period`, keyed by rewrite name.

    `period` keeps the flow's stated delays, `scaled` multiplies them by the
    ratio of the new period to the old one. `scaled` is present only when it
    differs from `period`, so a file that derives its delays from the period
    has one rewrite.
    """
    old = clock_period(text)
    if old is None:
        raise Refused("the file states no clock period")
    first, changes = _rewrite(text, period, None)
    ratio = period / old
    result = {
        "period": {"text": first, "changes": dict(changes, delays=0)},
    }
    if abs(ratio - 1.0) > 1e-12:
        second, changes2 = _rewrite(text, period, ratio)
        if second != first:
            result["scaled"] = {"text": second, "changes": changes2}
    return result, old, ratio


def sourced_platform_files(text):
    """The platform files a constraints file sources through PLATFORM_DIR."""
    found = []
    for line in text.splitlines():
        match = SOURCE.match(line)
        if match and match.group(1) not in found:
            found.append(match.group(1))
    return found


def inline_platform(text, platform_files):
    """Replace `source $::env(PLATFORM_DIR)/x` lines with the platform's text.

    OpenROAD's `read_sdc` has no PLATFORM_DIR, and a score must show the whole
    constraint set, so the platform file is inlined and hashed in the record.
    `platform_files` maps a relative name to its text; a name it lacks is
    refused.
    """
    out = []
    used = []
    for line in text.splitlines():
        match = SOURCE.match(line)
        if match:
            name = match.group(1)
            if name not in platform_files:
                raise Refused(
                    "the constraints file sources %s, which was not exported" % name
                )
            out.append("# inlined from the platform file %s" % name)
            out.append(platform_files[name].rstrip("\n"))
            used.append(name)
        else:
            out.append(line)
    return "\n".join(out) + "\n", used
