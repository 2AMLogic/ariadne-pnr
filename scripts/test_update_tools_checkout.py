"""Exercise the published /repo:update-tools checkout selection in disposable clones."""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SURFACES = (".claude", ".agents")
BRANCH = "tooling/update-repo-skills-0.31.2"
# Stands in for .loom/scripts/worktree.sh: reuse the issue worktree if it
# exists, otherwise create it on feature/<name>.
HELPER = """#!/usr/bin/env bash
wt="$(cd "$(dirname "$0")/../.." && pwd -P)/.loom/worktrees/issue-$2"
[ -d "$wt" ] || git worktree add -q -b "feature/$3" "$wt" origin/main >&2
printf '{"worktreePath":"%s"}\\n' "$wt"
"""


def selection_block(surface):
    text = (ROOT / surface / "skills/repo/references/update-tools-update.md").read_text()
    block = re.search(r"```bash\n(# The one checkout.*?)\n```", text, re.S)[1]
    for placeholder, value in (("<this-repo>", "$REPO"), ("<tool>", "repo-skills"), ("<new>", "0.31.2")):
        block = block.replace(placeholder, value)
    return block


class CheckoutSelection(unittest.TestCase):
    def clone(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        fixture = Path(temp.name).resolve()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(
            GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
            GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
            GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid",
        )
        self.origin, self.repo = fixture / "origin", fixture / "work"
        self.git(fixture, "init", "-q", "-b", "main", self.origin)
        (self.origin / ".gitignore").write_text("/.loom/\n")
        self.git(self.origin, "add", ".gitignore")
        self.git(self.origin, "commit", "-q", "-m", "base")
        self.git(fixture, "clone", "-q", self.origin, self.repo)
        (self.repo / ".loom").mkdir()

    def git(self, cwd, *args):
        return subprocess.check_output(["git", *args], cwd=cwd, env=self.env, text=True).strip()

    def select(self, surface, issue=""):
        script = (
            "default_branch_requires_pr() { :; }\n"
            f"{selection_block(surface)}\n"
            'printf "%s\\n" "$LAND"'
        )
        return subprocess.run(
            ["bash", "-c", script], cwd=self.repo,
            env={**self.env, "REPO": str(self.repo), "DEFAULT": "main", "CUR": "main",
                 "FORCE_BRANCH": "1", "ISSUE_NUMBER": issue},
            capture_output=True, text=True, timeout=30,
        )

    def selected(self, surface, issue=""):
        result = self.select(surface, issue)
        self.assertEqual(result.returncode, 0, result.stderr)
        return Path(result.stdout.splitlines()[-1])

    def helper(self):
        script = self.repo / ".loom/scripts/worktree.sh"
        script.parent.mkdir()
        script.write_text(HELPER)
        script.chmod(0o755)

    def test_retry_after_skip(self):
        for surface in SURFACES:
            with self.subTest(surface):
                self.clone()
                land = self.selected(surface)
                self.git(self.origin, "commit", "-q", "--allow-empty", "-m", "newer")
                self.assertEqual(self.selected(surface), land)
                self.assertEqual(self.git(land, "rev-parse", "HEAD"),
                                 self.git(self.origin, "rev-parse", "HEAD"))
                # A branch left behind without its worktree is also reusable.
                self.git(self.repo, "worktree", "remove", land)
                self.assertEqual(self.selected(surface), land)

    def test_retry_preserves_existing_work(self):
        for surface in SURFACES:
            with self.subTest(surface):
                self.clone()
                land = self.selected(surface)
                (land / "note").write_text("unfinished\n")
                self.assertEqual(self.select(surface).returncode, 1)
                self.assertEqual((land / "note").read_text(), "unfinished\n")
                self.git(land, "add", "note")
                self.git(land, "commit", "-q", "-m", "work")
                tip = self.git(land, "rev-parse", "HEAD")
                self.assertEqual(self.select(surface).returncode, 1)
                self.git(self.repo, "worktree", "remove", land)
                self.assertEqual(self.select(surface).returncode, 1)
                self.assertEqual(self.git(self.repo, "rev-parse", BRANCH), tip)

    def test_existing_issue_worktree_is_refused(self):
        for surface in SURFACES:
            with self.subTest(surface):
                self.clone()
                self.helper()
                issue = self.repo / ".loom/worktrees/issue-17"
                self.git(self.repo, "worktree", "add", "-q", "-b", "feature/issue-17", issue)
                self.git(issue, "commit", "-q", "--allow-empty", "-m", "feature work")
                tip = self.git(issue, "rev-parse", "HEAD")
                result = self.select(surface, issue="17")
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn("feature/issue-17", result.stderr)
                self.assertEqual(self.git(issue, "rev-parse", "HEAD"), tip)

    def test_new_issue_worktree_is_accepted_and_retryable(self):
        for surface in SURFACES:
            with self.subTest(surface):
                self.clone()
                self.helper()
                land = self.selected(surface, issue="17")
                self.assertEqual(self.git(land, "branch", "--show-current"), f"feature/{BRANCH}")
                self.assertEqual(self.selected(surface, issue="17"), land)


if __name__ == "__main__":
    unittest.main()
