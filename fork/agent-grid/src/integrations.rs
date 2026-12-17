use crate::{
    client::{Client, Result},
    model::{Agent, agents_from},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
const LINK_USAGE: &str = "Usage: link set <pr|mr|site> <url> [pane], link clear <pr|mr|site> [pane], or link add|remove mr <url> [pane]";

fn link_key(kind: &str, index: usize) -> String {
    format!("grid_{kind}_{index}")
}

pub fn links(tokens: &Value) -> [Option<String>; 3] {
    let mut links = LINKS.map(|(kind, _, _)| link(tokens, kind));
    if links[1].is_none() {
        links[1] = tokens.as_object().and_then(|entries| {
            entries.keys().find_map(|key| {
                let kind = key.strip_prefix("grid_")?.strip_suffix("_0")?;
                let id = kind.strip_prefix("mrs_")?;
                (id.len() == 20
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
                .then(|| link(tokens, kind))
                .flatten()
            })
        });
    }
    links
}

fn link(tokens: &Value, kind: &str) -> Option<String> {
    let mut url = tokens[link_key(kind, 0)].as_str()?.to_owned();
    for i in 1..LINK_CHUNKS {
        let Some(part) = tokens[link_key(kind, i)].as_str() else {
            break;
        };
        url.push_str(part);
    }
    valid_url(&url).then_some(url)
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
        return Err(LINK_USAGE.into());
    };
    if !LINKS.iter().any(|(key, _, _)| *key == kind) {
        return Err("Choose pr, mr, or site".into());
    }
    let multiple = matches!(verb.as_str(), "add" | "remove");
    if multiple && kind != "mr" {
        return Err("Use link add or remove for MRs".into());
    }
    let (url, pane) = match (verb.as_str(), target) {
        ("set" | "add" | "remove", [url]) => (Some(url.as_str()), None),
        ("set" | "add" | "remove", [url, pane]) => (Some(url.as_str()), Some(pane.as_str())),
        ("clear", []) => (None, None),
        ("clear", [pane]) => (None, Some(pane.as_str())),
        _ => return Err(LINK_USAGE.into()),
    };
    let pane = pane
        .map(str::to_owned)
        .or_else(|| std::env::var("HERDR_PANE_ID").ok())
        .ok_or("Specify the agent pane")?;
    let tokens = if let Some(url) = url.filter(|_| multiple) {
        let remove = verb == "remove";
        let mut updates = mr_link_tokens(url, remove)?;
        if remove {
            let snapshot = client.snapshot()?;
            if snapshot["agents"].as_array().is_some_and(|agents| {
                agents.iter().any(|agent| {
                    agent["pane_id"].as_str() == Some(pane.as_str())
                        && link(&agent["tokens"], "mr").as_deref() == Some(url)
                })
            }) {
                updates.extend(link_tokens("mr", None)?);
            }
        }
        updates
    } else {
        link_tokens(kind, url)?
    };
    client.report_tokens(&pane, &tokens)
}

fn mr_link_tokens(url: &str, remove: bool) -> Result<Vec<(String, Option<String>)>> {
    // URL-derived keys let independent MRs be updated without rewriting a pane's links.
    let digest = format!("{:x}", Sha256::digest(url.as_bytes()));
    let mut tokens = link_tokens(&format!("mrs_{}", &digest[..20]), Some(url))?;
    if remove {
        for (_, value) in &mut tokens {
            *value = None;
        }
    }
    Ok(tokens)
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
    #[cfg(not(target_os = "macos"))]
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

    #[test]
    fn mr_edits_leave_siblings_and_legacy_link_tokens_intact() {
        let one = "https://gitlab.com/first/-/merge_requests/1";
        let two = format!("https://gitlab.com/{}/-/merge_requests/2", "x".repeat(140));
        let legacy = "https://gitlab.com/legacy/-/merge_requests/3";
        let pr = "https://github.com/org/project/pull/4";
        let site = "https://example.com/site";
        let mut tokens = json!({});
        let mut apply = |updates: Vec<(String, Option<String>)>| {
            for (key, value) in updates {
                assert!(key.len() <= 32);
                tokens[key] = json!(value);
            }
            links(&tokens)
        };
        apply(link_tokens("pr", Some(pr)).unwrap());
        apply(link_tokens("site", Some(site)).unwrap());
        apply(link_tokens("mr", Some(legacy)).unwrap());
        apply(mr_link_tokens(one, false).unwrap());
        let links = apply(mr_link_tokens(&two, false).unwrap());
        assert_eq!(
            links,
            [Some(pr.into()), Some(legacy.into()), Some(site.into())]
        );
        apply(mr_link_tokens(one, true).unwrap());
        let links = apply(link_tokens("mr", None).unwrap());
        assert_eq!(links, [Some(pr.into()), Some(two), Some(site.into())]);
    }
}
