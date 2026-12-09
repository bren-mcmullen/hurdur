use super::{Result, plugin_root, write_config};
use std::{env, fs, io, path::PathBuf};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, value};

struct ConfigFile {
    path: PathBuf,
    original: String,
    doc: DocumentMut,
}

impl ConfigFile {
    fn read(mut path: PathBuf) -> Result<Self> {
        let original = match fs::symlink_metadata(&path) {
            Ok(_) => {
                path = path
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let doc = original.parse().map_err(|e: toml_edit::TomlError| {
            format!("Invalid TOML in {} at {:?}", path.display(), e.span())
        })?;
        Ok(Self {
            path,
            original,
            doc,
        })
    }

    fn save(&self) -> Result<()> {
        let new = self.doc.to_string();
        if new != self.original {
            write_config(&self.path, &self.original, &new)?;
            println!("Configured {}", self.path.display());
        }
        Ok(())
    }
}

fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

fn add_feeds(doc: &mut DocumentMut, grid: &str, sidebar: &str) -> Result<()> {
    let sections = doc
        .entry("sections")
        .or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let mut count = sections
        .as_array_of_tables()
        .map(ArrayOfTables::len)
        .or_else(|| sections.as_array().map(|items| items.len()))
        .ok_or("sidebar-sections.toml: expected an array of sections")?;

    let wrapper = shell_quote(&format!("{grid}/publish-sidebar.sh"));
    for (title, interval, timeout) in [
        ("mrs", 60, 45),
        ("artifacts", 30, 30),
        ("shortcut", 180, 60),
    ] {
        if (0..count).any(|i| {
            sections[i]
                .get("title")
                .and_then(Item::as_str)
                .is_some_and(|existing| existing.eq_ignore_ascii_case(title))
        }) {
            continue;
        }
        if count >= 8 {
            return Err(format!(
                "sidebar-sections.toml: no room for {title} within Hurdur's eight sections"
            ));
        }
        let producer = match title {
            "shortcut" => format!(
                "python3 {} >/dev/null",
                shell_quote(&format!("{sidebar}/shortcut.py"))
            ),
            _ => shell_quote(&format!("{sidebar}/{title}.sh")),
        };
        let mut feed = Table::new();
        feed["title"] = value(title);
        feed["command"] = value(format!("sh {wrapper} {title} {producer}"));
        feed["interval_seconds"] = value(interval);
        feed["timeout_seconds"] = value(timeout);
        if let Some(array) = sections.as_array_mut() {
            array.push(feed.into_inline_table());
        } else if let Some(array) = sections.as_array_of_tables_mut() {
            array.push(feed);
        }
        count += 1;
    }
    Ok(())
}

fn apply_colors(doc: &mut dyn TableLike, defaults: &Table) -> Result<()> {
    for (key, setting) in defaults.iter() {
        let Some(group) = setting.as_table() else {
            doc.entry(key).or_insert_with(|| setting.clone());
            continue;
        };
        if let Some(existing) = doc.get_mut(key) {
            let target = existing
                .as_table_like_mut()
                .ok_or_else(|| format!("Expected {key} to be a TOML table"))?;
            apply_colors(target, group)?;
        } else {
            doc.insert(key, setting.clone());
        }
    }
    Ok(())
}

pub(super) fn configure(args: &[String]) -> Result<()> {
    let preset = match args {
        [] => false,
        [arg] if arg == "--bren" => true,
        _ => return Err("Usage: sh fork/agent-grid/install.sh --hurdur [--bren]".into()),
    };
    let grid = plugin_root()?;
    let sidebar = grid
        .parent()
        .ok_or("Missing fork directory")?
        .join("sidebar");
    for source in ["mrs.sh", "artifacts.sh", "shortcut.py"] {
        if !sidebar.join(source).is_file() {
            return Err(format!(
                "Missing provider: {}",
                sidebar.join(source).display()
            ));
        }
    }
    let config = if let Some(path) = env::var_os("HERDR_CONFIG_PATH") {
        PathBuf::from(path)
    } else if let Some(path) = env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(path).join("herdr/config.toml")
    } else {
        crate::platform::herdr_config()
    };
    let mut pin = ConfigFile::read(config.with_file_name("agent-grid.toml"))?;
    let grid = grid.to_str().ok_or("Grid checkout path must be UTF-8")?;
    pin.doc
        .entry("command")
        .or_insert(value(format!("{grid}/bin/herdr-agent-grid")));
    let mut feeds = ConfigFile::read(config.with_file_name("sidebar-sections.toml"))?;
    add_feeds(
        &mut feeds.doc,
        grid,
        sidebar.to_str().ok_or("Sidebar path must be UTF-8")?,
    )?;
    if preset {
        pin.doc.entry("width").or_insert(value(101));
        // Right is the pin's default on both versions of the fork.
        let mut appearance = ConfigFile::read(config)?;
        let colors = include_str!("bren-colors.toml")
            .parse::<DocumentMut>()
            .map_err(|e| e.to_string())?;
        apply_colors(appearance.doc.as_table_mut(), colors.as_table())?;
        appearance.save()?;
    }
    feeds.save()?;
    pin.save()?;
    println!("Grid setup complete. Start or reattach the local Hurdur client to load it.");
    Ok(())
}
