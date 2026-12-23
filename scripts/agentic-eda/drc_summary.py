#!/usr/bin/env python3
"""Summarise a KLayout DRC report (.lyrdb) as JSON.

Runs INSIDE the pinned, network-less container on a report produced from an
untrusted layout, so it only parses XML:

  drc_summary.py --lyrdb report.lyrdb --out summary.json

The count is the number of <item> elements, which is what the flow's own
Makefile counts, grouped by the category each item names.
"""

import argparse
import collections
import json
import sys
import xml.etree.ElementTree as ElementTree

EXAMPLES = 40


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lyrdb", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()

    categories = {}
    per_category = collections.Counter()
    items = 0
    completed = False
    for _, element in ElementTree.iterparse(args.lyrdb, events=("end",)):
        tag = element.tag.rsplit("}", 1)[-1]
        if tag == "category":
            name = element.findtext("name")
            if name is not None:
                categories[len(categories)] = name.strip()
        elif tag == "item":
            items += 1
            index = element.findtext("category")
            if index is not None and index.strip().lstrip("-").isdigit():
                per_category[int(index)] += 1
            element.clear()
        elif tag == "layout-report":
            completed = True
    by_name = collections.Counter()
    for index, count in per_category.items():
        by_name[categories.get(index, "category %s" % index)] += count
    result = {
        "schema_version": 1,
        "status": "verified" if completed else "unverified",
        "violations": items,
        "categories_checked": len(categories),
        "by_category": dict(by_name.most_common(EXAMPLES)),
    }
    if not completed:
        result["reason"] = "the report has no closing layout-report element"
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(result, handle, indent=1, sort_keys=True)
        handle.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
