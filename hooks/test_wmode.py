"""Tests for hooks/wmode.py: python3 -m unittest discover -s hooks -p 'test_*.py'"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "wmode.py")


class WMode(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.home = os.path.join(self.tmp.name, "home")
        os.makedirs(self.home)
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "repo"))
        os.makedirs(os.path.join(self.repo, "sub"))
        subprocess.run(["git", "init", "-q", self.repo], check=True)
        self.plain = os.path.join(self.tmp.name, "plain")
        os.makedirs(self.plain)
        self.state = os.path.join(self.home, ".workgraph", "wmode.json")

    def tearDown(self):
        self.tmp.cleanup()

    def env(self, **extra):
        e = {k: v for k, v in os.environ.items() if k != "WG_AGENT"}
        e.update(HOME=self.home, CLAUDE_PLUGIN_ROOT="/plug", GIT_CEILING_DIRECTORIES=self.tmp.name)
        e.update(extra)
        return e

    def cmd(self, *args, cwd=None):
        p = subprocess.run(
            [sys.executable, SCRIPT, *args], cwd=cwd or self.repo, env=self.env(),
            capture_output=True, text=True,
        )
        return p.returncode, json.loads(p.stdout)

    def hook(self, prompt, cwd=None, **env):
        event = {"hook_event_name": "UserPromptSubmit", "prompt": prompt, "cwd": cwd or self.repo}
        p = subprocess.run(
            [sys.executable, SCRIPT, "hook"], input=json.dumps(event), env=self.env(**env),
            capture_output=True, text=True,
        )
        self.assertEqual(p.returncode, 0)
        return p.stdout

    def test_off_by_default_and_the_hook_stays_silent(self):
        self.assertEqual(self.cmd("status")[1]["wmode"], "off")
        self.assertEqual(self.hook("add rate limiting"), "")
        self.assertFalse(os.path.exists(self.state))

    def test_on_routes_prompts_in_that_repo_and_its_subdirectories(self):
        code, out = self.cmd("on", cwd=os.path.join(self.repo, "sub"))
        self.assertEqual((code, out["wmode"], out["repo"], out["changed"]), (0, "on", self.repo, True))
        text = self.hook("add rate limiting", cwd=os.path.join(self.repo, "sub"))
        self.assertIn("w-mode is ON for " + self.repo, text)
        self.assertIn("/plug/skills/work/SKILL.md", text)

    def test_slash_commands_bypass_and_empty_prompts_are_left_alone(self):
        self.cmd("on")
        for p in ["/workgraph:w off", "  /help", "raw: just do it", "   "]:
            self.assertEqual(self.hook(p), "", p)

    def test_a_factory_stage_is_never_routed(self):
        self.cmd("on")
        self.assertEqual(self.hook("fix the test", WG_AGENT="1"), "")

    def test_other_repos_and_non_repos_are_unaffected(self):
        self.cmd("on")
        self.assertEqual(self.hook("do it", cwd=self.plain), "")
        code, out = self.cmd("on", cwd=self.plain)
        self.assertEqual(code, 2)
        self.assertIn("per repo", out["error"])

    def test_toggle_off_and_idempotence(self):
        self.assertEqual(self.cmd("toggle")[1]["wmode"], "on")
        self.assertEqual(self.cmd("on")[1]["changed"], False)
        self.assertEqual(self.cmd("toggle")[1]["wmode"], "off")
        self.assertEqual(self.cmd("off")[1]["changed"], False)
        with open(self.state) as f:
            self.assertEqual(json.load(f), {"version": 1, "repos": {}})

    def test_an_unreadable_file_is_never_overwritten(self):
        os.makedirs(os.path.dirname(self.state))
        for bad in ["{not json", "[]", '{"version": 9, "repos": {}}']:
            with open(self.state, "w") as f:
                f.write(bad)
            code, out = self.cmd("on")
            self.assertEqual(code, 2, bad)
            self.assertIn("by hand", out["error"])
            with open(self.state) as f:
                self.assertEqual(f.read(), bad)
            self.assertEqual(self.hook("do it"), "")

    def test_bad_hook_input_never_blocks(self):
        p = subprocess.run(
            [sys.executable, SCRIPT, "hook"], input="garbage", env=self.env(),
            capture_output=True, text=True,
        )
        self.assertEqual((p.returncode, p.stdout), (0, ""))

    def test_unknown_command(self):
        self.assertEqual(self.cmd("maybe")[0], 2)


if __name__ == "__main__":
    unittest.main()
