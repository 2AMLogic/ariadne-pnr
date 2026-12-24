"""Tests for drc_summary.py, the reader of a KLayout DRC report.

KLayout 0.30.7 closes a report with a report-database element and names each
item's category in quotes; an older documentation named the root
layout-report and gave the category's index. A run that was cut off leaves no
closing root at all.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

import drc_summary

REPORT = """<?xml version="1.0" encoding="utf-8"?>
<%(root)s>
 <categories>
  <category><name>metal2.width</name></category>
  <category><name>metal2.space</name></category>
  <category><name>via2.space</name></category>
 </categories>
 <items>
  <item><category>%(first)s</category><values><value>edge-pair: (2.13,0;2.13,0.5)|(2.07,0.5;2.07,0)</value></values></item>
  <item><category>%(second)s</category></item>
  <item><category>%(first)s</category></item>
 </items>
</%(root)s>
"""
QUOTED = {"first": "'metal2.space'", "second": "'metal2.width'"}
INDEXED = {"first": "1", "second": "0"}
LAST_ITEM = "  <item><category>'metal2.width'</category></item>\n"


class SummaryTest(unittest.TestCase):
    def summary(self, text):
        with tempfile.TemporaryDirectory() as directory:
            report = os.path.join(directory, "report.lyrdb")
            out = os.path.join(directory, "summary.json")
            with open(report, "w", encoding="utf-8") as handle:
                handle.write(text)
            done = subprocess.run(
                [sys.executable, drc_summary.__file__, "--lyrdb", report, "--out", out],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual((done.returncode, done.stderr), (0, ""))
            with open(out, encoding="utf-8") as handle:
                return json.load(handle)

    def test_items_are_counted_by_the_category_they_name(self):
        for root in ("report-database", "layout-report"):
            for form in (QUOTED, INDEXED):
                with self.subTest(root=root, form=form["first"]):
                    self.assertEqual(
                        self.summary(REPORT % dict(form, root=root)),
                        {
                            "schema_version": 1,
                            "status": "verified",
                            "violations": 3,
                            "categories_checked": 3,
                            "by_category": {"metal2.space": 2, "metal2.width": 1},
                        },
                    )

    def test_a_category_that_names_neither_is_kept_as_itself(self):
        summary = self.summary(REPORT % dict(QUOTED, first="'other.rule'", root="report-database"))
        self.assertEqual(summary["by_category"], {"other.rule": 2, "metal2.width": 1})

    def test_a_report_cut_off_before_its_root_closes_is_unverified(self):
        text = REPORT % dict(QUOTED, root="report-database")
        for cut, items in (("</items>\n", 3), (LAST_ITEM, 2)):
            with self.subTest(cut=cut):
                summary = self.summary(text[: text.index(cut) + len(cut)])
                self.assertEqual(summary["status"], "unverified")
                self.assertIn("reason", summary)
                self.assertEqual(summary["violations"], items)


if __name__ == "__main__":
    unittest.main()
