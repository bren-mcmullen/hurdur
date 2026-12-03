use crate::{
    activity,
    client::{Client, Result},
};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const PLUGIN_ID: &str = "herdr-agent-grid";
const LABEL: &str = "Agent Grid Panel";

enum Panel<'a> {
    Running(&'a Value),
    Restored(&'a Value),
}

impl Panel<'_> {
    fn pane(&self) -> &Value {
        match self {
            Self::Running(pane) | Self::Restored(pane) => pane,
        }
    }
}

pub fn startup(client: &Client) -> Result<()> {
    activity::reset()?;
    run(client, &[], true)
}

pub fn run(client: &Client, args: &[String], restore: bool) -> Result<()> {
    let (verb, target) = match args {
        [] if restore => ("restore", None),
        [] => ("toggle", None),
        [verb] if verb == "toggle" || verb == "open" => (verb.as_str(), None),
        [verb, target] if verb == "toggle" || verb == "open" => {
            (verb.as_str(), Some(target.as_str()))
        }
        _ => return Err("Usage: panel [toggle|open] [target-pane]".into()),
    };
    let plugin_root =
        env::var_os("HERDR_PLUGIN_ROOT").ok_or("Use the herdr-agent-grid.panel plugin action")?;
    let root = activity::session_dir()?;
    fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let lock_path = root.join("panel-lock");
    match fs::create_dir(&lock_path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err("The Agent Grid panel is already being updated".into());
        }
        Err(err) => return Err(err.to_string()),
    }
    let _lock = PanelLock(lock_path);
    let snapshot = client.snapshot()?;
    let panes = snapshot["panes"]
        .as_array()
        .ok_or("Herdr did not list panes")?;
    let candidate = find(client, panes, Path::new(&plugin_root))?;
    let anchor = root.join("panel-anchor");
    if let Some(panel) = candidate {
        if verb == "open" && matches!(panel, Panel::Running(_)) {
            return Ok(());
        }
        let id = panel.pane()["pane_id"]
            .as_str()
            .ok_or("Panel has no pane ID")?;
        let tab = &panel.pane()["tab_id"];
        let neighbor = panes
            .iter()
            .find(|pane| pane["tab_id"] == *tab && pane["pane_id"] != id)
            .and_then(|pane| pane["pane_id"].as_str())
            .ok_or("The grid panel has no sibling pane")?;
        let target = fs::read_to_string(&anchor)
            .ok()
            .filter(|saved| {
                panes
                    .iter()
                    .any(|pane| pane["pane_id"] == saved.as_str() && pane["tab_id"] == *tab)
            })
            .unwrap_or_else(|| neighbor.to_owned());
        if verb == "toggle" {
            close(client, &panel, id)?;
            return save_anchor(&anchor, &target);
        }
        if matches!(panel, Panel::Restored(_)) {
            close(client, &panel, id)?;
            return open(client, &anchor, &target);
        }
        return Ok(());
    }
    if !restore {
        let saved = fs::read_to_string(&anchor).ok();
        let target = target
            .or_else(|| {
                saved
                    .as_deref()
                    .filter(|id| panes.iter().any(|pane| pane["pane_id"] == *id))
            })
            .or_else(|| snapshot["focused_pane_id"].as_str())
            .ok_or("Choose a pane to open the panel beside")?;
        open(client, &anchor, target)?;
    }
    Ok(())
}

fn find<'a>(client: &Client, panes: &'a [Value], root: &Path) -> Result<Option<Panel<'a>>> {
    let mut restored = None;
    for pane in panes {
        let Some(id) = pane["pane_id"].as_str() else {
            continue;
        };
        let Some(cwd) = pane["cwd"].as_str() else {
            continue;
        };
        if !matches!(pane["label"].as_str(), Some(LABEL | "Agent Grid")) || Path::new(cwd) != root {
            continue;
        }
        let result = client.call(
            "pane.process_info",
            json!({"pane_id":id}),
            &["pane", "process-info", "--pane", id],
        )?;
        let info = &result["process_info"];
        let Some(foreground) = info["foreground_processes"].as_array() else {
            continue;
        };
        for process in foreground {
            let argv = &process["argv"];
            let program = argv[0].as_str().unwrap_or_default();
            let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
            if matches!(name, "herdr-agent-grid" | "herdr-agent-grid.exe") && argv[1] == "--stay" {
                return Ok(Some(Panel::Running(pane)));
            }
            if foreground.len() == 1
                && process["pid"] == info["shell_pid"]
                && process["cwd"].as_str() == Some(cwd)
                && matches!(
                    name.trim_start_matches('-'),
                    "zsh"
                        | "bash"
                        | "fish"
                        | "sh"
                        | "dash"
                        | "ksh"
                        | "nu"
                        | "cmd.exe"
                        | "powershell.exe"
                        | "pwsh.exe"
                )
            {
                restored = Some(Panel::Restored(pane));
            }
        }
    }
    Ok(restored)
}

fn close(client: &Client, panel: &Panel<'_>, id: &str) -> Result<()> {
    let params = json!({"pane_id":id});
    if matches!(panel, Panel::Running(_)) {
        client.call(
            "plugin.pane.close",
            params,
            &["plugin", "pane", "close", id],
        )?;
    } else {
        client.call("pane.close", params, &["pane", "close", id])?;
    }
    Ok(())
}

fn save_anchor(anchor: &Path, target: &str) -> Result<()> {
    fs::write(anchor, target).map_err(|err| err.to_string())
}

fn open(client: &Client, anchor: &Path, target: &str) -> Result<()> {
    client.call(
        "plugin.pane.open",
        json!({
            "plugin_id": PLUGIN_ID, "entrypoint": "panel", "target_pane_id": target,
            "direction": "right", "focus": false
        }),
        &[
            "plugin",
            "pane",
            "open",
            "--plugin",
            PLUGIN_ID,
            "--entrypoint",
            "panel",
            "--target-pane",
            target,
            "--direction",
            "right",
            "--no-focus",
        ],
    )?;
    save_anchor(anchor, target)
}

struct PanelLock(PathBuf);

impl Drop for PanelLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}
