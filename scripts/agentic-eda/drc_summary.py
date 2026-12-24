#!/usr/bin/env python3
"""Summarise a KLayout DRC report (.lyrdb) as JSON.

Runs INSIDE the pinned, network-less container on a report produced from an
untrusted layout, so it only parses XML:

  drc_summary.py --lyrdb report.lyrdb --out summary.json

The count is the number of <item> elements, which is what the flow's own
Makefile counts, grouped by the category each item names. A report counts as
complete only when its root element closes: KLayout 0.30.7 names that element
report-database, and an older documentation named it layout-report, so the
summary relies on neither name.
"""

import argparse
import collections
import json
import sys
import xml.etree.ElementTree as ElementTree

EXAMPLES = 40


def category_name(text, categories):
    """The category an item names: KLayout 0.30.7 writes its name in quotes,
    an older documentation its index among the categories."""
    text = (text or "").strip()
    if text.startswith("'") and text.endswith("'"):
        return text[1:-1]
    if text.lstrip("-").isdigit() and int(text) in categories:
        return categories[int(text)]
    return "category %s" % text if text else "no category"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lyrdb", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()

    categories = {}
    per_category = collections.Counter()
    items = 0
    completed = False
    reason = None
    depth = 0
    try:
        for event, element in ElementTree.iterparse(args.lyrdb, events=("start", "end")):
            if event == "start":
                depth += 1
                continue
            depth -= 1
            tag = element.tag.rsplit("}", 1)[-1]
            if tag == "category":
                name = element.findtext("name")
                if name is not None:
                    categories[len(categories)] = name.strip()
            elif tag == "item":
                items += 1
                per_category[category_name(element.findtext("category"), categories)] += 1
                element.clear()
            elif depth == 0:
                completed = True
    except ElementTree.ParseError as error:
        reason = "the report is not complete XML: %s" % error
    result = {
        "schema_version": 1,
        "status": "verified" if completed else "unverified",
        "violations": items,
        "categories_checked": len(categories),
        "by_category": dict(per_category.most_common(EXAMPLES)),
    }
    if not completed:
        result["reason"] = reason or "the report's root element does not close"
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(result, handle, indent=1, sort_keys=True)
        handle.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
