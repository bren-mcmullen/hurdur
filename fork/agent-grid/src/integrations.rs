use crate::{
    client::{Client, Result},
    model::{Agent, agents_from},
};
use serde_json::{Value, json};
use std::collections::HashSet;

const REVIEW_LEAD: &str = "grid_review_lead";
const REVIEW_READY: &str = "grid_review_ready";

pub const LINKS: [(&str, char, &str); 3] = [
    ("pr", 'p', "GitHub PR"),
    ("mr", 'm', "GitLab MR"),
    ("site", 'o', "Site"),
];
const LINK_CHUNKS: usize = 3;
const CHUNK_SIZE: usize = 80;

fn link_key(kind: &str, index: usize) -> String {
    format!("grid_{kind}_{index}")
}

pub fn links(tokens: &Value) -> [Option<String>; 3] {
    LINKS.map(|(kind, _, _)| {
        let first = tokens[link_key(kind, 0)].as_str()?;
        let mut url = first.to_owned();
        for i in 1..LINK_CHUNKS {
            let Some(part) = tokens[link_key(kind, i)].as_str() else {
                break;
            };
            url.push_str(part);
        }
        valid_url(&url).then_some(url)
    })
}

pub(crate) fn valid_url(url: &str) -> bool {
    let Some((scheme, location)) = url.split_once("://") else {
        return false;
    };
    matches!(scheme, "http" | "https")
        && !location.is_empty()
        && !location.starts_with(['/', '?', '#'])
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn review_lead(tokens: &Value) -> &str {
    tokens[REVIEW_LEAD].as_str().unwrap_or_default()
}

pub fn review_ready(tokens: &Value) -> &str {
    tokens[REVIEW_READY].as_str().unwrap_or_default()
}

pub fn review_peer<'a>(agent: &Agent, agents: &'a [Agent]) -> Option<&'a Agent> {
    agents
        .iter()
        .find(|a| a.pane_id == agent.review_lead)
        .or_else(|| agents.iter().find(|a| a.review_lead == agent.pane_id))
}

pub fn status(agents: &[Agent]) -> Value {
    let ids: HashSet<_> = agents.iter().map(|a| a.pane_id.as_str()).collect();
    let rows = agents
        .iter()
        .map(|a| {
            json!({
                "pane_id": a.pane_id,
                "number": (!a.number.is_empty()).then_some(&a.number),
                "name": a.name,
                "title": a.title,
                "workspace": a.workspace,
                "status": a.status,
                "needs_attention": a.needs_attention(),
                "reviews_for": ids.contains(a.review_lead.as_str()).then_some(&a.review_lead),
                "review_back": !a.review_ready.is_empty(),
            })
        })
        .collect::<Vec<_>>();
    json!({ "agents": rows })
}

pub fn review(client: &Client, args: &[String]) -> Result<()> {
    let snapshot = client.snapshot()?;
    let agents = agents_from(&snapshot);
    let lookup = |pane: &str| {
        agents
            .iter()
            .find(|a| a.pane_id == pane)
            .ok_or_else(|| format!("No agent in pane {pane}"))
    };
    match args {
        [verb, lead, reviewer] if verb == "link" || verb == "ready" => {
            let lead = lookup(lead)?;
            let reviewer = lookup(reviewer)?;
            if lead.pane_id == reviewer.pane_id {
                return Err("Choose different lead and reviewer panes".into());
            }
            if verb == "link" {
                client.report_tokens(
                    &reviewer.pane_id,
                    &[(REVIEW_LEAD.into(), Some(lead.pane_id.clone()))],
                )
            } else if reviewer.review_lead == lead.pane_id {
                client.report_tokens(
                    &lead.pane_id,
                    &[(REVIEW_READY.into(), Some(reviewer.name.clone()))],
                )
            } else {
                Err("Link the reviewer to the lead first".into())
            }
        }
        [verb, pane] if verb == "clear" => {
            let pane = lookup(pane)?;
            clear_review(client, &pane.pane_id)
        }
        _ => Err(
            "Usage: review link|ready <lead-pane> <reviewer-pane>, or review clear <lead-pane>"
                .into(),
        ),
    }
}

pub fn clear_review(client: &Client, pane: &str) -> Result<()> {
    client.report_tokens(pane, &[(REVIEW_READY.into(), None)])
}

pub fn related(client: &Client, args: &[String]) -> Result<()> {
    let [verb, kind, target @ ..] = args else {
        return Err(
            "Usage: link set <pr|mr|site> <url> [pane], or link clear <pr|mr|site> [pane]".into(),
        );
    };
    if !LINKS.iter().any(|(key, _, _)| *key == kind) {
        return Err("Choose pr, mr, or site".into());
    }
    let (url, pane) = match (verb.as_str(), target) {
        ("set", [url]) => (Some(url.as_str()), None),
        ("set", [url, pane]) => (Some(url.as_str()), Some(pane.as_str())),
        ("clear", []) => (None, None),
        ("clear", [pane]) => (None, Some(pane.as_str())),
        _ => {
            return Err(
                "Usage: link set <pr|mr|site> <url> [pane], or link clear <pr|mr|site> [pane]"
                    .into(),
            );
        }
    };
    let pane = pane
        .map(str::to_owned)
        .or_else(|| std::env::var("HERDR_PANE_ID").ok())
        .ok_or("Specify the agent pane")?;
    let tokens = link_tokens(kind, url)?;
    client.report_tokens(&pane, &tokens)
}

fn link_tokens(kind: &str, url: Option<&str>) -> Result<Vec<(String, Option<String>)>> {
    let mut chunks = Vec::new();
    if let Some(url) = url {
        if !valid_url(url) || url.chars().count() > LINK_CHUNKS * CHUNK_SIZE {
            return Err("Use an HTTP(S) URL up to 240 characters without spaces".into());
        }
        let chars = url.chars().collect::<Vec<_>>();
        chunks.extend(
            chars
                .chunks(CHUNK_SIZE)
                .map(|chunk| chunk.iter().collect::<String>()),
        );
    }
    Ok((0..LINK_CHUNKS)
        .map(|i| (link_key(kind, i), chunks.get(i).cloned()))
        .collect())
}

pub fn open_url(url: &str) -> Result<()> {
    if !valid_url(url) {
        return Err("Invalid HTTP(S) link".into());
    }
    #[cfg(target_os = "macos")]
    let command = ("open", vec![url]);
    #[cfg(windows)]
    let command = ("rundll32.exe", vec!["url.dll,FileProtocolHandler", url]);
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let command = ("xdg-open", vec![url]);

    let mut child = std::process::Command::new(command.0)
        .args(command.1)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| err.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_links_round_trip_and_replacement_clears_unused_chunks() {
        let long = format!(
            "https://gitlab.com/{}/-/merge_requests/1234",
            "x".repeat(127)
        );
        let mut tokens = json!({});
        for (key, value) in link_tokens("mr", Some(&long)).unwrap() {
            tokens[key] = json!(value);
        }
        assert_eq!(links(&tokens)[1].as_deref(), Some(long.as_str()));
        for (key, value) in link_tokens("mr", Some("https://gitlab.com/new")).unwrap() {
            tokens[key] = json!(value);
        }
        assert_eq!(links(&tokens)[1].as_deref(), Some("https://gitlab.com/new"));
        assert!(link_tokens("mr", Some("file:///etc/hosts")).is_err());
    }
}
