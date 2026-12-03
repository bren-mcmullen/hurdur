use crate::{
    client::{Client, Result},
    model::{Agent, agents_from, clean},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const HISTORY_LIMIT: usize = 16;

pub fn session_dir() -> Result<PathBuf> {
    let path =
        env::var_os("HERDR_PLUGIN_STATE_DIR").ok_or("Run this through the Agent Grid plugin")?;
    let session = env::var_os("HERDR_SOCKET_PATH").or_else(|| env::var_os("HERDR_SESSION"));
    let mut hash = DefaultHasher::new();
    session.hash(&mut hash);
    Ok(PathBuf::from(path).join(format!("{:016x}", hash.finish())))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Completion {
    pub pane_id: String,
    pub terminal_id: String,
    pub number: String,
    pub title: String,
    pub workspace: String,
    pub unix_ms: u64,
}

impl Completion {
    pub fn live<'a>(&self, agents: &'a [Agent]) -> Option<&'a Agent> {
        agents.iter().find(|a| {
            a.pane_id == self.pane_id
                && !self.terminal_id.is_empty()
                && a.terminal_id == self.terminal_id
        })
    }
}

fn paths(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    entries.sort_unstable_by(|a, b| b.cmp(a));
    entries
}

pub fn recent() -> Vec<Completion> {
    session_dir().map_or_else(|_| vec![], |dir| read(&dir.join("recent")))
}

fn read(dir: &Path) -> Vec<Completion> {
    paths(dir)
        .into_iter()
        .take(HISTORY_LIMIT)
        .filter_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
        .collect()
}

pub fn reset() -> Result<()> {
    let directory = session_dir()?.join("recent");
    for path in paths(&directory) {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.to_string()),
        }
    }
    Ok(())
}

pub fn record(client: &Client) -> Result<()> {
    let event: Value =
        serde_json::from_str(&env::var("HERDR_PLUGIN_EVENT_JSON").map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let data = &event["data"];
    if data["agent_status"] != "done" {
        return Ok(());
    }
    let Some(pane_id) = data["pane_id"].as_str() else {
        return Ok(());
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let snapshot = client.snapshot()?;
    let Some(agent) = agents_from(&snapshot)
        .into_iter()
        .find(|a| a.pane_id == pane_id)
    else {
        return Ok(());
    };
    let entry = Completion {
        pane_id: agent.pane_id,
        terminal_id: agent.terminal_id,
        number: agent.number,
        title: clean(&agent.title),
        workspace: clean(&agent.workspace),
        unix_ms: stamp,
    };
    write(&session_dir()?.join("recent"), &entry)
}

fn write(dir: &Path, entry: &Completion) -> Result<()> {
    fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let file = dir.join(format!("{:020}-{}", entry.unix_ms, std::process::id()));
    let contents = serde_json::to_vec(entry).map_err(|err| err.to_string())?;
    let temporary = file.with_extension("tmp");
    let result = fs::write(&temporary, contents)
        .and_then(|()| fs::rename(&temporary, file.with_extension("json")));
    if let Err(err) = result {
        let _ = fs::remove_file(temporary);
        return Err(err.to_string());
    }
    for old in paths(dir).into_iter().skip(HISTORY_LIMIT) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_and_old_rows_cannot_jump_to_reused_panes() {
        let dir = tempfile::tempdir().unwrap();
        for unix_ms in 0..20 {
            write(
                dir.path(),
                &Completion {
                    pane_id: "w1:p1".into(),
                    terminal_id: "old-terminal".into(),
                    number: "2".into(),
                    title: "hurdur".into(),
                    workspace: "work".into(),
                    unix_ms,
                },
            )
            .unwrap();
        }
        let entries = read(dir.path());
        assert_eq!(entries.len(), HISTORY_LIMIT);
        assert_eq!(entries[0].unix_ms, 19);
        let mut agent = Agent {
            pane_id: "w1:p1".into(),
            terminal_id: "new-terminal".into(),
            ..Default::default()
        };
        assert!(entries[0].live(std::slice::from_ref(&agent)).is_none());
        agent.terminal_id = "old-terminal".into();
        assert!(entries[0].live(&[agent]).is_some());
    }
}
