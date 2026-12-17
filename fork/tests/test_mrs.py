"""Exercise the MR feed's pane-number prefixes with isolated CLI fixtures."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


class MrPrefixes(unittest.TestCase):
    def test_exact_urls_legacy_links_and_ambiguous_owners(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            prefix = "https://gitlab.com/" + "long-project/" * 7
            urls = [f"{prefix}-/merge_requests/{iid}" for iid in range(1, 5)]
            legacy, one, two, ambiguous = urls

            def tokens(key, url):
                return {f"{key}_{i // 80}": url[i : i + 80] for i in range(0, len(url), 80)}

            def attached(url):
                digest = hashlib.sha256(url.encode()).hexdigest()[:20]
                return tokens(f"grid_mrs_{digest}", url)

            state = {"result": {"snapshot": {
                "tabs": [{"tab_id": f"t{i}", "workspace_id": "w"} for i in range(1, 4)],
                "agents": [
                    {"pane_id": "p1", "tab_id": "t2", "tokens": {
                        **tokens("grid_mr", legacy),
                        **attached(one), **attached(two), **attached(ambiguous),
                    }},
                    {"pane_id": "p2", "tab_id": "t3", "tokens": attached(ambiguous)},
                ],
            }}}
            candidates = [
                {"project_id": 1, "iid": i, "web_url": url, "title": f"MR {i}",
                 "state": "opened", "references": {"full": f"group/project!{i}"},
                 "updated_at": "2026-01-01T00:00:00Z"}
                for i, url in enumerate(urls, 1)
            ]
            (root / "candidates.json").write_text(json.dumps(candidates))
            for name, script in {
                "herdr": 'cat "$FIXTURE/snapshot.json"',
                "gh": "printf '[]'",
                "glab": """case "$2" in
                *state=opened*) cat "$FIXTURE/candidates.json" ;;
                *state=merged*) printf '[]' ;;
                *) printf '{"detailed_merge_status":"mergeable"}' ;;
                esac""",
            }.items():
                path = root / name
                path.write_text("#!/bin/sh\n" + script + "\n")
                path.chmod(0o755)

            feed = Path(__file__).resolve().parents[1] / "sidebar/mrs.sh"
            env = dict(os.environ, FIXTURE=directory, XDG_STATE_HOME=directory,
                       HERDR_BIN_PATH=str(root / "herdr"),
                       PATH=f"{root}:{os.environ['PATH']}")

            def prefixes():
                (root / "snapshot.json").write_text(json.dumps(state))
                result = subprocess.check_output(["bash", feed], env=env, text=True)
                return {
                    row["url"]: row["lines"][0][0]["text"].strip()
                    for row in map(json.loads, result.splitlines())
                }

            self.assertEqual(prefixes(), {
                legacy: "2 project !1", one: "2 project !2",
                two: "2 project !3", ambiguous: "project !4",
            })
            pane_tokens = state["result"]["snapshot"]["agents"][0]["tokens"]
            for key in attached(one):
                del pane_tokens[key]
            self.assertEqual(prefixes(), {
                legacy: "2 project !1", one: "project !2",
                two: "2 project !3", ambiguous: "project !4",
            })
