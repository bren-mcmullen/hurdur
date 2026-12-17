# Set up the pinned Agent Grid

From the Hurdur checkout on macOS or Linux, run

```sh
sh fork/agent-grid/install.sh --hurdur
```

Start or reattach the local Hurdur client to load the pin. It opens on the right when the terminal has room. Cmd+G toggles it.

Use the Hurdur fork as your `herdr` executable. The setup builds the fork Grid with Cargo (Rust 1.88+). Keep the checkout at the same location since the client runs its binary and feed scripts from there. The feeds use Bash and `jq`.

| Feed | What it needs |
| --- | --- |
| MRs | Your existing `glab` login supplies your recent GitLab MRs. An authenticated `gh` adds GitHub PRs. Use `fork/agent-grid/bin/herdr-agent-grid link add mr <URL> <pane>` for each MR on a live pane. Use `link remove mr <URL> <pane>` to unlink one. Use `link set pr` for GitHub PRs. |
| Artifacts | Recent Claude Code transcripts in `~/.claude/projects` or Codex Sites in `~/.codex/sessions` and `~/.codex/archived_sessions`. Either source works on its own. Overrides are `CLAUDE_PROJECTS_DIR` and `CODEX_HOME`. The reader uses `shasum`. |
| Shortcut | Python 3 and `SHORTCUT_API_TOKEN` in the environment that starts the Hurdur client. The feed shows the token owner's In Progress cards. With the token unset, the feed stays hidden. |

**Optional appearance preset.** Append `--bren` to the setup command for a 101-column Grid, a purple Hurdur sidebar, and colored agent rows. Right is the default side. Existing settings take precedence, including a side you set explicitly and a width saved by dragging the divider.

To hide an individual artifact from the local pane, add its exact URL on a line in `~/.local/state/hurdur-sidebar/artifacts/hidden-urls.txt`. If you set `XDG_STATE_HOME`, use that directory in place of `~/.local/state`. The next refresh applies the change.

Setup fills missing settings in `agent-grid.toml` and adds missing feeds to `sidebar-sections.toml`. The preset also fills missing colors and rows in `config.toml`. Files live in `~/.config/herdr/`, or the directory selected by `XDG_CONFIG_HOME/herdr` or `HERDR_CONFIG_PATH`. An existing section with the same title keeps its command and refresh settings. A custom command must publish its rows through `fork/agent-grid/publish-sidebar.sh` to show them in the Grid. Existing files get a backup when edited.
