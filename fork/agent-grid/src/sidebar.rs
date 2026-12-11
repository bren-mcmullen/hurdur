use crate::{
    integrations::valid_url,
    model::{Rect, clip, max_columns, width},
    platform,
    view::Draw,
};
use ratatui::style::{Modifier, Style};
use serde::Deserialize;
use std::{
    collections::HashMap,
    env,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const GROUPS: [(&str, &str); 3] = [
    ("Artifacts", "artifacts.jsonl"),
    ("MRs", "mrs.jsonl"),
    ("Shortcut", "shortcut.jsonl"),
];
const MAX_MR_ROWS: usize = 5;
const MAX_BYTES: u64 = 256 * 1024;
const MIN_BOX_WIDTH: usize = 20;
const MIN_PREVIEW_ROWS: usize = 3;
const MIN_AGENT_HEIGHT: usize = 12;

#[derive(Clone, Default, PartialEq)]
pub struct Sidebar {
    cards: [Vec<Card>; GROUPS.len()],
    shortcut_enabled: bool,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Card {
    url: Option<String>,
    lines: Vec<Vec<Span>>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Span {
    text: String,
    color: Option<String>,
    #[serde(default)]
    bold: bool,
}

pub fn cache_dir() -> PathBuf {
    env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| platform::home().join(".local/state"))
        .join("hurdur-sidebar/grid")
}

impl Sidebar {
    pub fn reload(&mut self, dir: &Path, shortcut_available: bool) -> bool {
        let mut changed = false;
        for (index, ((_, filename), cards)) in GROUPS.iter().zip(&mut self.cards).enumerate() {
            if index == 2 && !shortcut_available {
                continue;
            }
            let max_rows = if index == 1 { MAX_MR_ROWS } else { usize::MAX };
            let Some(new) = read_cards(&dir.join(filename), max_rows) else {
                continue;
            };
            if index == 2 && !self.shortcut_enabled {
                self.shortcut_enabled = true;
                changed = true;
            }
            if new != *cards {
                *cards = new;
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn artifacts_min_height(&self, width: usize, height: usize) -> Option<usize> {
        if width < MIN_BOX_WIDTH {
            return None;
        }
        let [artifacts, _, shortcut] = &self.cards;
        if max_columns(width) == 1 {
            let sections = usize::from(!artifacts.is_empty()) + usize::from(!shortcut.is_empty());
            let minimum = sections * 3;
            return (sections > 0 && height >= minimum).then_some(minimum);
        }
        let rows = artifacts.len().max(shortcut.len());
        let minimum = rows.min(MIN_PREVIEW_ROWS) + 2;
        (rows > 0 && height >= minimum).then_some(minimum)
    }

    pub fn layout(&self, width: usize, height: usize) -> Regions {
        let compact = max_columns(width) == 1;
        let wanted = self.cards[1].len();
        let rows = wanted.min(height.saturating_sub(MIN_AGENT_HEIGHT + 2));
        if rows == 0 || rows < wanted.min(MIN_PREVIEW_ROWS) || width < MIN_BOX_WIDTH {
            return Regions {
                agent_height: height,
                mrs: None,
                compact,
            };
        }
        let list_height = rows + 2;
        let agent_height = height - list_height;
        Regions {
            agent_height,
            compact,
            mrs: Some(Rect {
                x: 0,
                y: agent_height - 2,
                width,
                height: list_height,
            }),
        }
    }
}

fn read_cards(path: &Path, max_rows: usize) -> Option<Vec<Card>> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    let cards = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Card>(line).ok())
        .filter(|card| !card.lines.is_empty())
        .take(max_rows)
        .collect::<Vec<_>>();
    (!cards.is_empty() || text.trim().is_empty()).then_some(cards)
}

pub struct Regions {
    pub agent_height: usize,
    mrs: Option<Rect>,
    compact: bool,
}

#[derive(Default)]
pub struct CardView {
    cards: Vec<(Rect, String)>,
}

impl CardView {
    pub fn draw(
        &mut self,
        sidebar: &Sidebar,
        regions: &Regions,
        artifacts: Option<Rect>,
        artifacts_selected: bool,
        frame: &mut Vec<Draw>,
    ) {
        self.cards.clear();
        for (index, region) in [artifacts, regions.mrs].into_iter().enumerate() {
            let Some(area) = region else {
                continue;
            };
            let cards = &sidebar.cards[index];
            let shortcut = &sidebar.cards[2];
            let rows = area.height - 2;
            let split = index == 0 && sidebar.shortcut_enabled && rows >= 3;
            let border_style = if index == 0 && artifacts_selected {
                "accent"
            } else {
                "border"
            };
            if index == 0 && regions.compact {
                self.draw_compact_feeds(sidebar, area, border_style, frame);
                continue;
            }
            let title = if index == 0 && cards.is_empty() && !split {
                2
            } else {
                index
            };
            draw_section(frame, area, GROUPS[title].0, border_style);
            if split {
                let entries = rows - 1;
                let artifact_rows = entries.div_ceil(2);
                let divider = area.y + 1 + artifact_rows;
                self.draw_entries(
                    frame,
                    area,
                    area.y + 1,
                    &cards[..cards.len().min(artifact_rows)],
                );
                let border = "─".repeat(area.width - 2);
                put(frame, area.x, divider, format!("├{border}┤"), border_style);
                put(frame, area.x + 2, divider, " Shortcut ", "brand");
                self.draw_entries(
                    frame,
                    area,
                    divider + 1,
                    &shortcut[..shortcut.len().min(entries - artifact_rows)],
                );
            } else {
                let cards = if title == 2 { shortcut } else { cards };
                self.draw_entries(frame, area, area.y + 1, &cards[..cards.len().min(rows)]);
            }
        }
    }

    fn draw_compact_feeds(
        &mut self,
        sidebar: &Sidebar,
        mut area: Rect,
        border_style: &str,
        frame: &mut Vec<Draw>,
    ) {
        let [artifacts, _, shortcut] = &sidebar.cards;
        let sections = usize::from(!artifacts.is_empty()) + usize::from(!shortcut.is_empty());
        let rows = area.height - sections * 2;
        let artifact_rows = if artifacts.is_empty() || shortcut.is_empty() {
            rows.min(artifacts.len())
        } else {
            rows.div_ceil(2)
                .max(rows.saturating_sub(shortcut.len()))
                .min(artifacts.len())
                .min(rows - 1)
        };
        let shortcut_rows = (rows - artifact_rows).min(shortcut.len());
        for (index, count) in [(0, artifact_rows), (2, shortcut_rows)] {
            if count > 0 {
                area.height = count + 2;
                draw_section(frame, area, GROUPS[index].0, border_style);
                self.draw_entries(frame, area, area.y + 1, &sidebar.cards[index][..count]);
                area.y += area.height;
            }
        }
    }

    fn draw_entries(&mut self, frame: &mut Vec<Draw>, area: Rect, top: usize, entries: &[Card]) {
        let x = area.x + 1;
        let width = area.width - 2;
        for (offset, card) in entries.iter().enumerate() {
            let y = top + offset;
            draw_row(frame, x, y, width, card);
            if let Some(url) = card.url.as_deref().filter(|url| valid_url(url)) {
                self.cards.push((
                    Rect {
                        x,
                        y,
                        width,
                        height: 1,
                    },
                    url.to_owned(),
                ));
            }
        }
    }

    pub fn link_at(&self, x: usize, y: usize) -> Option<&str> {
        self.cards
            .iter()
            .find(|(rect, _)| contains(*rect, x, y))
            .map(|(_, url)| url.as_str())
    }
}

pub(crate) fn draw_section(frame: &mut Vec<Draw>, area: Rect, title: &str, style: &str) {
    let border = "─".repeat(area.width - 2);
    put(frame, area.x, area.y, format!("╭{border}╮"), style);
    put(
        frame,
        area.x,
        area.y + area.height - 1,
        format!("╰{border}╯"),
        style,
    );
    put(
        frame,
        area.x + 2,
        area.y,
        clip(&format!(" {title} "), area.width - 3, true),
        "brand",
    );
    for row in area.y + 1..area.y + area.height - 1 {
        put(frame, area.x, row, "│", style);
        put(frame, area.x + area.width - 1, row, "│", style);
    }
}

fn contains(rect: Rect, x: usize, y: usize) -> bool {
    (rect.x..rect.x + rect.width).contains(&x) && (rect.y..rect.y + rect.height).contains(&y)
}

fn put(
    frame: &mut Vec<Draw>,
    x: usize,
    y: usize,
    text: impl Into<String>,
    style: impl Into<String>,
) {
    frame.push(Draw {
        x,
        y,
        text: text.into(),
        style: style.into(),
    });
}

fn draw_row(frame: &mut Vec<Draw>, x: usize, y: usize, available: usize, card: &Card) {
    let secondary = card.lines.get(1).map(Vec::as_slice).unwrap_or_default();
    let status_width = secondary
        .iter()
        .enumerate()
        .map(|(i, span)| {
            width(if i == 0 {
                span.text.trim_start()
            } else {
                &span.text
            })
        })
        .sum::<usize>()
        .min(available / 2);
    let title_width = available.saturating_sub(status_width + usize::from(status_width > 0));
    draw_spans(frame, x, y, title_width, &card.lines[0], false);
    if status_width > 0 {
        draw_spans(
            frame,
            x + available - status_width,
            y,
            status_width,
            secondary,
            true,
        );
    }
}

fn draw_spans(frame: &mut Vec<Draw>, x: usize, y: usize, limit: usize, spans: &[Span], trim: bool) {
    let mut offset = 0;
    for span in spans {
        let remaining = limit.saturating_sub(offset);
        if remaining == 0 {
            break;
        }
        let raw = if trim && offset == 0 {
            span.text.trim_start()
        } else {
            &span.text
        };
        let text = clip(raw, remaining, true);
        let color = span
            .color
            .as_deref()
            .and_then(|c| COLORS.iter().find(|(name, _)| *name == c))
            .map_or("text", |(name, _)| *name);
        let suffix = if span.bold { ":bold" } else { "" };
        let cells = width(&text);
        put(
            frame,
            x + offset,
            y,
            text,
            format!("sidebar:{color}{suffix}"),
        );
        offset += cells;
    }
}

const COLORS: [(&str, &str); 11] = [
    ("text", "normal"),
    ("subtext", "settled"),
    ("dim", "muted"),
    ("accent", "accent"),
    ("red", "failed"),
    ("green", "done"),
    ("yellow", "blocked"),
    ("blue", "tool:read"),
    ("mauve", "brand"),
    ("teal", "writing"),
    ("peach", "working"),
];

pub fn styles(styles: &mut HashMap<String, Style>) {
    for (name, base) in COLORS {
        let style = styles[base];
        styles.insert(format!("sidebar:{name}"), style);
        styles.insert(
            format!("sidebar:{name}:bold"),
            style.add_modifier(Modifier::BOLD),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_card_and_full_width_mr_list_keep_the_latest_rows() {
        let long_title = "MR 1 · Show the full title when the grid is wide enough";
        let cards = GROUPS.map(|(group, _)| {
            if group == "Shortcut" {
                return Vec::new();
            }
            (1..=5)
                .map(|number| Card {
                    url: Some(format!("https://example.test/{group}/{number}")),
                    lines: vec![vec![Span {
                        text: if group == "MRs" && number == 1 {
                            long_title.to_owned()
                        } else {
                            format!("{group} {number}")
                        },
                        color: Some("green".into()),
                        bold: false,
                    }]],
                })
                .collect()
        });
        let sidebar = Sidebar {
            cards,
            ..Sidebar::default()
        };
        let mut view = CardView::default();
        for height in 17..=19 {
            let regions = sidebar.layout(61, height);
            let count = height - 14;
            assert_eq!(regions.agent_height, 12);
            assert_eq!(regions.mrs.expect("MRs area").width, 61);
            let mut frame = Vec::new();
            let artifact = Rect {
                x: 20,
                y: 2,
                width: 30,
                height: count + 2,
            };
            view.draw(&sidebar, &regions, Some(artifact), false, &mut frame);
            assert_eq!(
                view.link_at(22, 3),
                Some("https://example.test/Artifacts/1")
            );
            assert_eq!(view.link_at(59, 11), Some("https://example.test/MRs/1"));
            assert_eq!(
                view.link_at(22, 2 + count),
                Some(format!("https://example.test/Artifacts/{count}").as_str())
            );
            assert!(view.link_at(59, 11 + count).is_none());
            assert!(view.link_at(60, 11).is_none());
            assert!(frame.iter().any(|draw| draw.style == "sidebar:green"));
            assert!(frame.iter().any(|draw| draw.text == long_title));
        }
        let mut frame = Vec::new();
        view.draw(&sidebar, &sidebar.layout(25, 22), None, false, &mut frame);
        assert!(!frame.iter().any(|draw| draw.text == long_title));
        assert!(
            frame
                .iter()
                .any(|draw| draw.text.starts_with("MR 1") && draw.text.ends_with('…'))
        );
    }

    #[test]
    fn artifacts_and_shortcut_share_one_card_with_clickable_status_rows() {
        let parse = |json| serde_json::from_str::<Card>(json).unwrap();
        let artifact =
            parse(r#"{"url":"https://example.test/artifact","lines":[[{"text":"Artifact"}]]}"#);
        let shortcut = parse(
            r#"{"url":"https://app.shortcut.com/testing/story/1","lines":[[{"text":"Story"}],[{"text":"In Progress","color":"peach"}]]}"#,
        );
        let mut sidebar = Sidebar {
            cards: [vec![artifact], Vec::new(), vec![shortcut; 5]],
            shortcut_enabled: true,
        };
        let mut view = CardView::default();
        let mut frame = Vec::new();
        let card = Rect {
            x: 0,
            y: 0,
            width: 36,
            height: 9,
        };
        view.draw(
            &sidebar,
            &sidebar.layout(73, 15),
            Some(card),
            true,
            &mut frame,
        );
        assert_eq!(view.link_at(1, 1), Some("https://example.test/artifact"));
        assert_eq!(view.link_at(1, 3), None);
        assert_eq!(view.link_at(1, 4), None);
        assert_eq!(
            view.link_at(34, 5),
            Some("https://app.shortcut.com/testing/story/1")
        );
        assert!(
            frame
                .iter()
                .any(|draw| draw.y == 4 && draw.text == " Shortcut ")
        );
        assert!(frame.iter().any(|draw| draw.y == 5
            && draw.text == "In Progress"
            && draw.style == "sidebar:peach"));
        sidebar.cards[2].clear();
        frame.clear();
        view.draw(
            &sidebar,
            &sidebar.layout(73, 15),
            Some(card),
            true,
            &mut frame,
        );
        assert!(
            frame
                .iter()
                .any(|draw| draw.y == 4 && draw.text == " Shortcut ")
        );
        assert_eq!(view.link_at(34, 5), None);
    }

    #[test]
    fn the_split_card_shows_more_rows_when_it_grows() {
        let dir = tempfile::tempdir().unwrap();
        for (group, filename) in GROUPS {
            let rows: String = (1..=8)
                .map(|number| {
                    format!(
                        "{{\"url\":\"https://example.test/{group}/{number}\",\"lines\":[[{{\"text\":\"Item {number}\"}}]]}}\n"
                    )
                })
                .collect();
            std::fs::write(dir.path().join(filename), rows).unwrap();
        }
        let mut sidebar = Sidebar::default();
        assert!(sidebar.reload(dir.path(), true));
        assert_eq!(sidebar.cards[1].len(), 5);

        let mut view = CardView::default();
        for rows in 4..=8 {
            let area = Rect {
                x: 0,
                y: 0,
                width: 36,
                height: rows * 2 + 3,
            };
            view.draw(
                &sidebar,
                &sidebar.layout(73, 15),
                Some(area),
                false,
                &mut Vec::new(),
            );
            assert_eq!(view.cards.len(), rows * 2);
            assert_eq!(
                view.link_at(1, rows),
                Some(format!("https://example.test/Artifacts/{rows}").as_str())
            );
            assert_eq!(view.link_at(1, rows + 1), None);
            assert_eq!(
                view.link_at(1, rows * 2 + 1),
                Some(format!("https://example.test/Shortcut/{rows}").as_str())
            );
        }
    }

    #[test]
    fn artifacts_take_the_last_agent_card_slot_and_are_reachable_on_the_next_page() {
        use crate::{
            model::{Agent, State},
            view::View,
        };

        let mut sidebar = Sidebar::default();
        sidebar.cards[0].push(Card {
            url: None,
            lines: vec![vec![Span {
                text: "Artifact".into(),
                color: None,
                bold: false,
            }]],
        });
        let state = State {
            agents: (1..=2)
                .map(|number| Agent {
                    pane_id: format!("p{number}"),
                    ..Agent::default()
                })
                .collect(),
            sidebar: std::sync::Arc::new(sidebar),
            ..State::default()
        };

        let mut wide = View::new(false);
        wide.arrange(&state, 160, 38);
        let last_slot = wide.geometry.rects[2];
        assert_eq!(wide.visible, [0, 1]);
        let artifact = wide.artifacts_area.expect("artifact card");
        assert_eq!(
            (artifact.x, artifact.y),
            (last_slot.x, last_slot.y + wide.top)
        );
        assert_eq!(
            (artifact.width, artifact.height),
            (last_slot.width, last_slot.height)
        );

        let mut narrow = View::new(false);
        narrow.arrange(&state, 36, 8);
        assert_eq!(narrow.visible, [0]);
        assert!(narrow.artifacts_area.is_none());
        narrow.move_by(&state, 3, false);
        narrow.arrange(&state, 36, 8);
        assert!(narrow.visible.is_empty());
        assert!(narrow.artifacts_area.is_some());
        assert!(narrow.artifacts_selected);
        narrow.move_by(&state, -1, false);
        narrow.arrange(&state, 36, 8);
        assert_eq!(narrow.selected, "p2");
        assert!(narrow.artifacts_area.is_none());
        narrow.arrange(&state, 36, 14);
        assert_eq!(narrow.visible, [0, 1]);
        let area = narrow.artifacts_area.expect("artifact card below agents");
        assert_eq!(area.y, narrow.top + 6);
        assert!(area.height >= 3);
    }

    #[test]
    fn invalid_cache_keeps_last_rows_and_empty_cache_clears_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mrs.jsonl");
        let mut data = Sidebar::default();
        std::fs::write(
            &path,
            r#"{"url":"https://example.test/1","lines":[[{"text":"MR 1"}]]}"#,
        )
        .unwrap();
        assert!(data.reload(dir.path(), true));
        std::fs::write(&path, "invalid").unwrap();
        assert!(!data.reload(dir.path(), true));
        assert_eq!(data.cards[1].len(), 1);
        std::fs::write(&path, "\n").unwrap();
        assert!(data.reload(dir.path(), true));
        assert!(data.cards[1].is_empty());
        std::fs::write(dir.path().join("shortcut.jsonl"), "").unwrap();
        assert!(data.reload(dir.path(), true));
        assert!(data.shortcut_enabled);
        let mut without_token = Sidebar::default();
        without_token.reload(dir.path(), false);
        assert!(!without_token.shortcut_enabled);
    }
}
