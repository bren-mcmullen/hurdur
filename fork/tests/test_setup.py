"""Run with Python 3.11+ on macOS or Linux."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest


FORK = Path(__file__).resolve().parents[1]


def read_toml(path):
    return tomllib.loads(path.read_text())


class ForkSetup(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        checkout = tempfile.TemporaryDirectory()
        cls.addClassCleanup(checkout.cleanup)
        cls.root = Path(checkout.name).resolve() / "Bren's $checkout" / "fork"
        shutil.copytree(FORK, cls.root, ignore=shutil.ignore_patterns(
            "target", "bin", "media", "__pycache__"))
        cls.installer = cls.root / "agent-grid/install.sh"

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.tmp = Path(temp.name)
        self.config = self.tmp / "xdg config/herdr"
        self.grid_cache = self.tmp / "state/hurdur-sidebar/grid"
        self.env = dict(os.environ, XDG_CONFIG_HOME=str(self.config.parent),
                        XDG_STATE_HOME=str(self.tmp / "state"),
                        CLAUDE_PROJECTS_DIR=str(self.tmp / "absent-claude"),
                        CODEX_HOME=str(self.tmp / "codex"))
        for key in ("HERDR_CONFIG_PATH", "SHORTCUT_API_TOKEN"):
            self.env.pop(key, None)

    def install(self, *flags, success=True):
        result = subprocess.run(["sh", self.installer, "--hurdur", *flags], env=self.env,
                                capture_output=True, text=True, cwd=self.tmp)
        self.assertEqual(result.returncode == 0, success, result.stderr)

    def test_install_and_rerun(self):
        self.install()
        pin = read_toml(self.config / "agent-grid.toml")
        binary = self.root / "agent-grid/bin/herdr-agent-grid"
        self.assertEqual(pin, {"command": str(binary)})
        self.assertTrue(os.access(binary, os.X_OK))
        self.assertFalse((self.config / "config.toml").exists())
        sections = read_toml(self.config / "sidebar-sections.toml")["sections"]
        self.assertEqual([s["title"] for s in sections], ["mrs", "artifacts", "shortcut"])
        before = {f.name: f.read_bytes() for f in self.config.iterdir()}
        self.install()
        self.assertEqual(before, {f.name: f.read_bytes() for f in self.config.iterdir()})

    def test_preset_and_custom_settings(self):
        self.install("--bren")
        self.assertEqual(read_toml(self.config / "agent-grid.toml")["width"], 101)
        appearance = read_toml(self.config / "config.toml")
        self.assertEqual(appearance["theme"]["custom"]["sidebar_bg"], "#2a2139")
        self.assertEqual(appearance["ui"]["sidebar"]["agents"]["rows"][0][1]["fg"], "#89b4fa")
        path = self.config / "agent-grid.toml"
        path.unlink()
        original = '# pinned\ncommand = "/custom/grid"\nwidth = 73\nside = "left"\ntoggle_key = "cmd+j"\n'
        target = self.tmp / "pin dotfile"
        target.write_text(original)
        path.symlink_to(target)
        self.env["HERDR_CONFIG_PATH"] = "xdg config/herdr/mine.toml"
        (self.config / "mine.toml").write_text('theme = { custom = { sidebar_bg = "#abcabc" } }\n')
        feeds = self.config / "sidebar-sections.toml"
        feeds.write_text('sections = [{title="MRs", command="my-mrs", interval_seconds=99}] # mine\n')
        self.install("--bren")
        self.install("--bren")
        self.assertTrue(path.is_symlink())
        self.assertEqual(target.read_text(), original)
        self.assertEqual(read_toml(self.config / "mine.toml")["theme"]["custom"]["sidebar_bg"], "#abcabc")
        self.assertIn("# mine", feeds.read_text())
        sections = read_toml(feeds)["sections"]
        self.assertEqual([s["title"] for s in sections], ["MRs", "artifacts", "shortcut"])
        self.assertEqual(sections[0], {"title": "MRs", "command": "my-mrs", "interval_seconds": 99})

    def test_providers(self):
        self.install()
        cmds = {s["title"]: s["command"] for s in read_toml(self.config / "sidebar-sections.toml")["sections"]}
        tools = self.tmp / "tools"
        tools.mkdir()
        for cli in ("glab", "gh", "herdr"):
            path = tools / cli
            path.write_text("#!/bin/sh\nexit 1\n")
            path.chmod(0o755)
        self.env["PATH"] = str(tools) + os.pathsep + self.env["PATH"]

        def feed(name):
            return subprocess.run(["/bin/sh", "-c", cmds[name]], env=self.env, capture_output=True, text=True)

        self.assertNotEqual(feed("mrs").returncode, 0)
        self.assertFalse((self.grid_cache / "mrs.jsonl").exists())
        (tools / "glab").write_text("""#!/bin/sh
case "$2" in
    *state=opened*) printf '%s' '[{"project_id":12,"iid":3,"state":"opened","title":"MR","references":{"full":"group/repo!3"},"web_url":"https://gitlab.example/mr","updated_at":"2026-12-01T00:00:00Z"}]' ;;
    *state=merged*) echo '[]' ;;
    projects/12/merge_requests/3) echo '{"detailed_merge_status":"mergeable"}' ;;
    *) exit 1 ;;
esac
""")
        (tools / "gh").write_text("""#!/bin/sh
[ "$1" = api ] || exit 1
echo '[{"repository":{"name":"hub"},"number":2,"title":"PR","updatedAt":"2026-12-02T00:00:00Z","url":"https://github.example/pr"}]'
""")
        (tools / "herdr").write_text("""#!/bin/sh
echo '{"result":{"snapshot":{"tabs":[{"tab_id":"t1","workspace_id":"w1"}],"agents":[{"tokens":{"grid_mr_0":"https://gitlab.example/mr"},"tab_id":"t1","pane_id":"p1"}]}}}'
""")
        self.env["HERDR_BIN_PATH"] = str(tools / "herdr")
        mrs = feed("mrs")
        self.assertEqual(mrs.returncode, 0, mrs.stderr)
        rows = [json.loads(line)["lines"][0][0]["text"].strip() for line in mrs.stdout.splitlines()]
        self.assertEqual(rows, ["hub #2", "1 repo !3"])
        off = feed("shortcut")
        self.assertEqual((off.returncode, off.stdout, off.stderr), (0, "", ""))
        self.assertFalse((self.grid_cache / "shortcut.jsonl").exists())
        # Stand in for the Shortcut API producer to verify the credential gate without network.
        fake_python = tools / "python3"
        fake_python.write_text("#!/bin/sh\n[ -f \"$1\" ] || exit 1\nprintf '%s\\n' '{\"lines\":[[{\"text\":\"story\"}]]}'\n")
        fake_python.chmod(0o755)
        self.env["SHORTCUT_API_TOKEN"] = "fixture"
        on = feed("shortcut")
        self.assertEqual((on.returncode, on.stdout, on.stderr), (0, "", ""))
        self.assertEqual(json.loads((self.grid_cache / "shortcut.jsonl").read_text())["lines"][0][0]["text"], "story")

        sessions = self.tmp / "codex/sessions"
        sessions.mkdir(parents=True)
        url = "https://" + ".".join(("demo", "example", "chatgpt", "site"))
        (sessions / "test.jsonl").write_text(json.dumps({
            "timestamp": "2026-12-01T00:00:00Z", "payload": {"type": "function_call_output", "output": url}
        }) + "\n")
        artifacts = feed("artifacts")
        self.assertEqual((artifacts.returncode, artifacts.stderr), (0, ""))
        self.assertEqual(json.loads(artifacts.stdout)["url"], url)
        self.assertEqual((self.grid_cache / "artifacts.jsonl").read_text(), artifacts.stdout)
        hidden = self.grid_cache.parent / "artifacts/hidden-urls.txt"
        hidden.write_text(url + "\n")
        removed = feed("artifacts")
        self.assertEqual((removed.returncode, removed.stderr, removed.stdout), (0, "", ""))
        self.assertEqual((self.grid_cache / "artifacts.jsonl").read_text(), "")

    def test_invalid_toml_preserved(self):
        self.config.mkdir(parents=True)
        feeds = self.config / "sidebar-sections.toml"
        feeds.write_text("not a table!")
        self.install("--bren", success=False)
        self.assertEqual([feeds], list(self.config.iterdir()))
        self.assertEqual(feeds.read_text(), "not a table!")


if __name__ == "__main__":
    unittest.main()
