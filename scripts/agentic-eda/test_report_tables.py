"""The committed report's tables render: GitHub drops a whole table whose
delimiter row differs from its header row in cell count."""

import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
DOCUMENTS = (
    HERE.parents[1] / "docs" / "evaluations" / "agentic-eda.md",
    HERE / "README.md",
)
DELIMITER = re.compile(r"^\|(\s*:?-+:?\s*\|)+\s*$")


def cells(row):
    """The number of cells in a pipe table row; an escaped pipe is text."""
    return len(re.findall(r"(?<!\\)\|", row.strip())) - 1


class ReportTableTest(unittest.TestCase):
    def test_delimiter_rows_match_their_headers(self):
        for path in DOCUMENTS:
            lines = path.read_text(encoding="utf-8").splitlines()
            tables = 0
            for number, (header, row) in enumerate(zip(lines, lines[1:]), 2):
                if header.startswith("|") and DELIMITER.match(row):
                    tables += 1
                    with self.subTest(document=path.name, line=number):
                        self.assertEqual(cells(row), cells(header))
            self.assertGreater(tables, 0, path.name)


if __name__ == "__main__":
    unittest.main()
