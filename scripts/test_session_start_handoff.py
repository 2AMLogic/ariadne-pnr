"""Exercise the published handoff preflights and startup hook in disposable checkouts."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
HOOKS = json.loads((ROOT / ".agents/hooks.json").read_text())
BRIDGE = (ROOT / ".agents" / HOOKS["repo-skills-handoff"]["SessionStart"][0]["command"]).resolve()
HANDOFF_COMMAND = ".claude/commands/repo/handoff.md"
HANDOFF_SKILL = ".agents/skills/repo-handoff/SKILL.md"


class SessionStartHandoff(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.fixture = Path(temp.name)
        self.checkout = self.fixture / "work tree"
        # Keep the disposable index and ignore rules independent of the caller.
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        subprocess.run(["git", "init", "-q", self.checkout], env=self.env, check=True)
        shutil.copyfile(ROOT / ".gitignore", self.checkout / ".gitignore")
        self.note = self.checkout / ".claude/handoff.md"
        for name in (
            ".agents/hooks.json",
            BRIDGE.relative_to(ROOT),
            ".claude/skills/repo/hooks/session-start-handoff.sh",
            "scripts/check-handoff-destination.sh",
        ):
            target = self.checkout / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / name, target)
        self.bridge = self.checkout / BRIDGE.relative_to(ROOT)

    def startup(self, role="", path=None, bridge=None):
        result = subprocess.run(
            [bridge or self.bridge],
            input=json.dumps({"hookEventName": "SessionStart", "cwd": str(self.checkout)}),
            env={
                **self.env,
                "PATH": path or self.env["PATH"],
                "LOOM_ROLE": role,
                "REPO_HANDOFF_SIBLING_ROOT": "",
            },
            capture_output=True, text=True, check=True, timeout=10,
        )
        return json.loads(result.stdout)

    def test_regular_note(self):
        self.note.write_text("Resume floorplan review.\n")
        self.assert_preflights(0)
        ignored = subprocess.check_output(
            ["git", "check-ignore", "-v", "--", ".claude/handoff.md"],
            cwd=self.checkout, env=self.env, text=True,
        )
        self.assertRegex(ignored, r"^\.gitignore:\d+:/\.claude/handoff\.md\t")
        message = self.startup()["injectSteps"][0]["systemMessage"]["systemMessage"]
        self.assertIn("Resume floorplan review.", message)
        self.assertEqual(self.startup(role="judge"), {})

    def test_linked_note(self):
        other = self.fixture / "other.md"
        other.write_text("A separate note.\n")
        self.note.symlink_to(other)
        self.assert_preflights(3, "must be a regular file")
        self.assertEqual(self.startup(), {})

    def test_dangling_note_link(self):
        self.note.symlink_to(self.fixture / "missing.md")
        self.assert_preflights(3, "must be a regular file")
        self.assertEqual(self.startup(), {})

    def test_linked_directory(self):
        directory = self.fixture / "other-notes"
        directory.mkdir()
        (directory / self.note.name).write_text("A separate note.\n")
        installed = self.fixture / "installed-claude"
        self.note.parent.rename(installed)
        self.note.parent.symlink_to(directory, target_is_directory=True)
        self.assert_preflights(3, "must be a real directory")
        self.assertEqual(self.startup(bridge=installed / self.bridge.relative_to(self.note.parent)), {})

    def test_hardlinked_note(self):
        other = self.fixture / "other.md"
        other.write_text("A separate note.\n")
        os.link(other, self.note)
        self.assert_preflights(3, "regular file with one link")
        self.assertEqual(self.startup(), {})

    def test_tracked_note(self):
        self.note.write_text("An indexed note.\n")
        subprocess.run(
            ["git", "add", "-f", "--", ".claude/handoff.md"],
            cwd=self.checkout, env=self.env, check=True,
        )
        self.assert_preflights(3, "is tracked in Git")
        self.assertEqual(self.startup(), {})
        self.note.unlink()
        self.assert_preflights(3, "is tracked in Git")

    def test_directory_at_note_path(self):
        self.note.mkdir()
        self.assert_preflights(3, "must be a regular file")
        self.assertEqual(self.startup(), {})

    def test_fifo_at_note_path(self):
        os.mkfifo(self.note)
        self.assert_preflights(3, "must be a regular file")
        self.assertEqual(self.startup(), {})

    def test_untracked_note_without_ignore_rule(self):
        self.note.write_text("Resume floorplan review.\n")
        ignore = self.checkout / ".gitignore"
        ignore.write_text("")
        self.assert_preflights(2, "Add /.claude/handoff.md to the root .gitignore")
        self.assertEqual(self.startup(), {})
        ignore.write_text("/.claude/handoff.md\n")
        self.assert_preflights(0)
        self.assertTrue(self.startup())

    def test_oversize_note(self):
        self.note.write_text("# Floorplan\n" + "body text\n" * 2048 + "## Review\n")
        message = self.startup()["injectSteps"][0]["systemMessage"]["systemMessage"]
        self.assertIn("OVERSIZE", message)
        self.assertIn("  - Floorplan\n  - Review", message)
        self.assertNotIn("body text", message)

    def path_without_python(self):
        tools = self.fixture / "tools"
        tools.mkdir()
        for name in ("bash", "git", "jq", "cat", "dirname", "date", "find", "mkdir"):
            (tools / name).symlink_to(shutil.which(name))
        return str(tools)

    def preflights(self):
        """Extract Antigravity's preflight and the published checks 4 and 3p."""
        for surface in (".claude", ".agents"):
            text = (ROOT / surface / "skills/repo/references/handoff-runtimes.md").read_text()
            yield f"antigravity {surface}", re.search(r"```bash\n(\(\n.*?\n\))\n```", text, re.S)[1]
        for name in (HANDOFF_COMMAND, HANDOFF_SKILL):
            text = (ROOT / name).read_text()
            destination = re.search(r"^# 4\..*\n(.+)$", text, re.M)[1]
            reader = re.search(r"^# 3p\..*?; false; \}$", text, re.S | re.M)[0]
            yield f"claude {name}", f"{destination} || exit $?\n{reader}"
            if name == HANDOFF_SKILL:
                yield "codex", destination

    def assert_preflights(self, status, diagnostic="", *, path=None, codex_status=None):
        for label, script in self.preflights():
            with self.subTest(label):
                result = subprocess.run(
                    ["bash", "-c", script], cwd=self.checkout,
                    env={**self.env, "PATH": path or self.env["PATH"]},
                    capture_output=True, text=True, timeout=10,
                )
                expected = codex_status if label == "codex" and codex_status is not None else status
                self.assertEqual(result.returncode, expected, result.stderr)
                if expected:
                    self.assertIn(diagnostic, result.stderr)

    def test_absent_note(self):
        self.assert_preflights(0)
        self.assertEqual(self.startup(), {})

    def test_restore_missing_pinned_reader(self):
        reader = ".claude/skills/repo/hooks/session-start-handoff.sh"
        self.assertIn(reader, (ROOT / ".repo/resync-ignore").read_text().splitlines())
        subprocess.run(["git", "add", "--", reader], cwd=self.checkout, env=self.env, check=True)
        subprocess.run(
            ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
             "commit", "-qm", "reader"],
            cwd=self.checkout, env=self.env, check=True,
        )
        for name in (HANDOFF_COMMAND, HANDOFF_SKILL):
            with self.subTest(name):
                repair = re.search(
                    r"^\| No script at the installed path \| `(git restore [^`]+)`",
                    (ROOT / name).read_text(), re.M,
                )[1]
                (self.checkout / reader).unlink()
                subprocess.run(["bash", "-c", repair], cwd=self.checkout, env=self.env, check=True)
                self.assertTrue(os.access(self.checkout / reader, os.X_OK))

    def test_preflight_without_python(self):
        self.note.write_text("Resume floorplan review.\n")
        path = self.path_without_python()
        self.assert_preflights(1, "python3 is unavailable", path=path, codex_status=0)
        # The condition the preflight reports: the registered reader stays silent.
        self.assertEqual(self.startup(path=path), {})
        self.note.unlink()
        self.note.mkdir()
        self.assert_preflights(3, "must be a regular file", path=path)


if __name__ == "__main__":
    unittest.main()
