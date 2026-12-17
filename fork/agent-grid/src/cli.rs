use crate::{
    VERSION, activity, app,
    client::{Client, Result},
    integrations,
    model::{AgentFocus, State, agents_from, demo_state, focused_agent_from, now},
    panel,
    sessions::Telemetry,
    view::View,
};
use std::{env, io::IsTerminal};
pub fn main(args: Vec<String>) -> Result<()> {
    if args.iter().any(|a| a == "--version") {
        println!("herdr-agent-grid {VERSION}");
        return Ok(());
    }
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        println!(
            "Herdr Agent Grid {VERSION}\n\nUsage: herdr-agent-grid [OPTIONS]\n       herdr-agent-grid install [--config PATH] [--open]\n       herdr-agent-grid open\n       herdr-agent-grid review link|ready <lead-pane> <reviewer-pane>\n       herdr-agent-grid review clear <lead-pane>\n       herdr-agent-grid link set <pr|mr|site> <url> [pane]\n       herdr-agent-grid link clear <pr|mr|site> [pane]\n       herdr-agent-grid link add|remove mr <url> [pane]\n\n  --demo             Six synthetic agents\n  --render           Plain-text frame\n  --subagents        Subagent cards (with --render)\n  --list             Agents as JSON\n  --status           Compact agent and review status as JSON\n  --doctor           Check the Herdr connection\n  --icons MODE       auto, font, unicode, ascii\n  --no-motion        Still phase indicators\n  --stay             Keep running after focusing an agent\n  --width N          Render width (1–1000, default 160)\n  --height N         Render height (1–300, default 44)\n  --version          Print version\n\nKeys: arrows/hjkl, Tab, / filter, f attention, c recent, z details, g review peer, s subagents, a this/all agents, PgUp/PgDn children, Enter focus, r refresh, q close"
        );
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "install") {
        return crate::install::run(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "open") {
        return open(&args[1..]);
    }
    let client = Client::default();
    match args.first().map(String::as_str) {
        Some("review") => return integrations::review(&client, &args[1..]),
        Some("link") => return integrations::related(&client, &args[1..]),
        Some("panel") => return panel::run(&client, &args[1..], false),
        Some("startup") => return panel::startup(&client),
        Some("record-completion") => return activity::record(&client),
        _ => {}
    }
    let mut status = false;
    let (mut demo, mut render, mut list, mut doctor, mut motion) = (
        false,
        false,
        false,
        false,
        env::var("HERDR_AGENT_GRID_MOTION")
            .or_else(|_| env::var("HERDR_GRID_MOTION"))
            .unwrap_or_default()
            != "off",
    );
    let (mut width, mut height) = (160usize, 44usize);
    let mut subagents = false;
    let mut stay = false;
    let mut icons = env::var("HERDR_AGENT_GRID_ICONS")
        .or_else(|_| env::var("HERDR_GRID_ICONS"))
        .unwrap_or("auto".into());
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--render" => render = true,
            "--subagents" => subagents = true,
            "--list" => list = true,
            "--status" => status = true,
            "--doctor" => doctor = true,
            "--no-motion" => motion = false,
            "--stay" => stay = true,
            "--width" | "--height" => {
                let n = iter
                    .next()
                    .ok_or(format!("Missing value for {arg}"))?
                    .parse::<usize>()
                    .map_err(|_| format!("Invalid {arg}"))?;
                if arg == "--width" {
                    width = n;
                } else {
                    height = n;
                }
            }
            "--icons" => icons = iter.next().ok_or("Missing icon mode")?.clone(),
            _ => return Err(format!("Unknown argument: {arg}")),
        }
    }
    if !(1..=1000).contains(&width) || !(1..=300).contains(&height) {
        return Err("Frame dimensions must be between 1×1 and 1000×300".into());
    }
    if !matches!(icons.as_str(), "auto" | "font" | "unicode" | "ascii") {
        return Err("Icon mode must be auto, font, unicode or ascii".into());
    }
    if !demo && env::var("HERDR_ENV").unwrap_or_default() != "1" {
        return Err("run from a Herdr pane (or use --demo)".into());
    }
    let client = if demo { None } else { Some(client) };
    let mut state = if demo {
        demo_state()
    } else if render || list || status || doctor {
        let snapshot = client.as_ref().unwrap().snapshot()?;
        let agents = agents_from(&snapshot);
        State {
            focused_agent: focused_agent_from(&snapshot, &agents),
            agents,
            updated: now(),
            ..State::default()
        }
    } else {
        State::default()
    };
    if doctor {
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"plugin":VERSION,"herdr":if demo{"demo"}else{"connected"},"agents":state.agents.len(),"socket":client.as_ref().and_then(|c|c.socket_path.as_ref()),"transport":client.as_ref().map(|c|if c.socket_path.is_some(){"socket"}else{"cli"})})).unwrap());
        return Ok(());
    }
    if list {
        println!("{}", serde_json::to_string_pretty(&state.agents).unwrap());
        return Ok(());
    }
    if status {
        println!("{}", integrations::status(&state.agents));
        return Ok(());
    }
    if render {
        let mut view = View::new(motion);
        view.icons = icons;
        view.follow_focus(&AgentFocus::Unknown, &state.focused_agent);
        view.arrange(&state, width, height);
        if let Some(c) = &client {
            let mut telemetry = Telemetry::with_client(c.clone());
            for a in &state.agents {
                state.metrics.insert(a.pane_id.clone(), telemetry.read(a));
            }
            let mut targets = app::targets(&view, &state);
            for agent in state
                .agents
                .iter()
                .filter(|agent| agent.provider() == "codex")
            {
                targets
                    .entry(agent.pane_id.clone())
                    .or_insert(crate::telemetry::CODEX_FOOTER_LINES);
            }
            for (id, lines) in targets {
                let codex = state
                    .agents
                    .iter()
                    .any(|agent| agent.pane_id == id && agent.provider() == "codex");
                let preview = state
                    .metrics
                    .get(&id)
                    .is_none_or(|m| m.call_source != "transcript");
                if !codex && !preview {
                    continue;
                }
                match c.read(&id, lines) {
                    Ok(text) => {
                        let text = crate::model::clean(&text);
                        if let Some(m) = state.metrics.get_mut(&id) {
                            if codex {
                                crate::telemetry::apply_codex_footer(m, &text);
                            }
                            if preview {
                                m.last_call = crate::telemetry::screen_call(&text);
                                if !m.last_call.is_empty() {
                                    m.call_source = "screen".into();
                                    m.call_at = Some(now());
                                }
                            }
                        }
                        if preview {
                            state.previews.insert(id, text);
                        }
                    }
                    Err(e) => {
                        state.errors.insert(id, e);
                    }
                }
            }
        }
        if subagents {
            view.enter_subagents(&state);
            state = crate::subagents::state(&state, &view.scope);
        }
        println!(
            "{}",
            app::plain_frame(&view.draw(&state, width, height, now(), 0.0), width, height)
        );
        return Ok(());
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("Needs a terminal; use the herdr-agent-grid.open plugin action".into());
    }
    app::run(
        client,
        if demo { Some(state) } else { None },
        motion,
        icons,
        stay,
    )
}
/// Plugin action: open the grid popup through the running Herdr, without a shell.
fn open(args: &[String]) -> Result<()> {
    if let Some(a) = args.first() {
        return Err(format!("Unknown open argument: {a}"));
    }
    let status = std::process::Command::new(crate::client::herdr_bin())
        .args([
            "plugin",
            "pane",
            "open",
            "--plugin",
            "herdr-agent-grid",
            "--entrypoint",
            "grid",
            "--focus",
        ])
        .status()
        .map_err(|e| format!("Cannot run Herdr: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Herdr could not open the grid ({status})"))
    }
}
