"""Exercise the installed Antigravity SessionStart hook in disposable checkouts."""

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
BRIDGE = ROOT / ".agents" / HOOKS["repo-skills-handoff"]["SessionStart"][0]["command"]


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
        self.note.parent.mkdir()

    def startup(self, role="", bridge=BRIDGE):
        result = subprocess.run(
            [bridge],
            input=json.dumps({"hookEventName": "SessionStart", "cwd": str(self.checkout)}),
            env={**self.env, "LOOM_ROLE": role, "REPO_HANDOFF_SIBLING_ROOT": ""},
            capture_output=True, text=True, check=True, timeout=10,
        )
        return json.loads(result.stdout)

    def test_regular_note(self):
        self.note.write_text("Resume floorplan review.\n")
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
        other.touch()
        self.note.symlink_to(other)
        self.assertEqual(self.startup(), {})

    def test_linked_directory(self):
        directory = self.fixture / "other"
        self.note.parent.rename(directory)
        (directory / self.note.name).touch()
        self.note.parent.symlink_to(directory, target_is_directory=True)
        self.assertEqual(self.startup(), {})

    def test_hardlinked_note(self):
        other = self.fixture / "other.md"
        other.touch()
        os.link(other, self.note)
        self.assertEqual(self.startup(), {})

    def test_tracked_note(self):
        self.note.touch()
        subprocess.run(
            ["git", "add", "-f", "--", ".claude/handoff.md"],
            cwd=self.checkout, env=self.env, check=True,
        )
        self.assertEqual(self.startup(), {})

    def test_oversize_note(self):
        self.note.write_text("# Floorplan\n" + "body text\n" * 2048 + "## Review\n")
        message = self.startup()["injectSteps"][0]["systemMessage"]["systemMessage"]
        self.assertIn("OVERSIZE", message)
        self.assertIn("  - Floorplan\n  - Review", message)
        self.assertNotIn("body text", message)

    def install_reader(self):
        for name in (".agents/hooks.json", ".claude/skills/repo/hooks/guard-agy-bridge.sh",
                     ".claude/skills/repo/hooks/session-start-handoff.sh"):
            target = self.checkout / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / name, target)

    def path_without_python(self):
        tools = self.fixture / "tools"
        tools.mkdir()
        for name in ("bash", "git", "jq", "cat", "dirname", "date", "mkdir"):
            (tools / name).symlink_to(shutil.which(name))
        return str(tools)

    def preflights(self):
        """The published Python-dependent check for each runtime and surface."""
        for surface in (".claude", ".agents"):
            text = (ROOT / surface / "skills/repo/references/handoff-runtimes.md").read_text()
            yield f"antigravity {surface}", re.search(r"```bash\n(\(\n.*?\n\))\n```", text, re.S)[1]
        for name in (".claude/commands/repo/handoff.md", ".agents/skills/repo-handoff/SKILL.md"):
            text = (ROOT / name).read_text()
            yield f"claude {name}", re.search(r"^# 3p\..*?; false; \}$", text, re.S | re.M)[0]

    def check_preflights(self, path):
        for label, script in self.preflights():
            with self.subTest(label):
                yield subprocess.run(
                    ["bash", "-c", script], cwd=self.checkout, env={**self.env, "PATH": path},
                    capture_output=True, text=True, timeout=10,
                )

    def test_preflight_with_python(self):
        self.install_reader()
        for result in self.check_preflights(self.env["PATH"]):
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_preflight_without_python(self):
        self.install_reader()
        self.note.write_text("Resume floorplan review.\n")
        path = self.path_without_python()
        for result in self.check_preflights(path):
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("python3 is unavailable", result.stderr)
        # The condition the preflight reports: the registered reader stays silent.
        bridge = self.checkout / BRIDGE.relative_to(ROOT)
        self.env["PATH"] = path
        self.assertEqual(self.startup(bridge=bridge), {})


if __name__ == "__main__":
    unittest.main()
