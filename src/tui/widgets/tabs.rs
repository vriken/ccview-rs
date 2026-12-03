use crate::tui::style::theme;
use crate::{
    session::{
        activity::{self, ActivityMap, IdleState},
        entry::SessionEntry,
    },
    store::{
        dismissed::Dismissed, favorite_dirs::FavoriteDirs, favorites::Favorites,
        important::ImportantSessions, on_hold::OnHoldSessions, order::ManualOrder,
    },
};
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use std::{collections::HashMap, ops::Range, path::Path};

const TAB_PADDING: usize = 2;
const TAB_SEPARATOR: usize = 1;
const OVERFLOW_MARKER_WIDTH: usize = 3;
const PINNED_TABS: usize = 3;
const FOCUS_MARKER: &str = "▶";
const DIR_STAR: &str = "★ ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TabKey {
    All,
    Favorites,
    Active,
    Dir(String),
}

impl TabKey {
    pub(crate) fn storage_key(&self) -> String {
        match self {
            TabKey::All => "all".to_owned(),
            TabKey::Favorites => "favorites".to_owned(),
            TabKey::Active => "active".to_owned(),
            TabKey::Dir(cwd) => format!("dir:{cwd}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tab {
    pub(crate) key: TabKey,
    pub(crate) label: String,
}

pub(crate) fn build_tabs(
    entries: &[SessionEntry],
    activity: &ActivityMap,
    dismissed: &Dismissed,
    favorite_dirs: &FavoriteDirs,
    visible: &dyn Fn(&SessionEntry) -> bool,
) -> Vec<Tab> {
    let mut directories: Vec<&str> = Vec::new();
    for entry in entries.iter().filter(|entry| visible(entry)) {
        if !directories.contains(&entry.cwd.as_str()) {
            directories.push(&entry.cwd);
        }
    }
    let mut labels = directory_labels(&directories);
    let mut order: Vec<usize> = (0..directories.len()).collect();
    order.sort_by_key(|&index| !favorite_dirs.contains(directories[index]));
    for &index in &order {
        if favorite_dirs.contains(directories[index]) {
            labels[index] = format!("{DIR_STAR}{}", labels[index]);
        }
    }
    let (waiting, working): (Vec<&SessionEntry>, Vec<&SessionEntry>) = entries
        .iter()
        .filter(|entry| visible(entry))
        .filter(|entry| entry_is_active(entry, activity, dismissed))
        .partition(|entry| is_waiting(entry, activity));
    let active_label = match (working.len(), waiting.len()) {
        (0, 0) => "Active".to_owned(),
        (count, 0) => format!("Active {count}"),
        (count, waits) => format!("Active {count} · {waits} waiting"),
    };
    let mut tabs = vec![
        Tab {
            key: TabKey::All,
            label: "All".to_owned(),
        },
        Tab {
            key: TabKey::Favorites,
            label: "★ Favorites".to_owned(),
        },
        Tab {
            key: TabKey::Active,
            label: active_label,
        },
    ];
    tabs.extend(order.into_iter().map(|index| Tab {
        key: TabKey::Dir(directories[index].to_owned()),
        label: labels[index].clone(),
    }));
    tabs
}

pub(crate) fn entry_is_active(
    entry: &SessionEntry,
    activity: &ActivityMap,
    dismissed: &Dismissed,
) -> bool {
    let session_activity = activity.get(&entry.session_id);
    !dismissed.contains(&entry.session_id)
        && activity::is_session_active(
            entry.live.as_ref().is_some_and(|live| live.pid_alive),
            session_activity,
        )
        && !closed_and_done(entry, session_activity)
}

fn closed_and_done(entry: &SessionEntry, activity: Option<&activity::Activity>) -> bool {
    activity::idle_state(entry, activity) == Some(IdleState::Done)
        && entry.dod.as_ref().is_some_and(|dod| dod.closing)
}

fn is_waiting(entry: &SessionEntry, activity: &ActivityMap) -> bool {
    activity::idle_state(entry, activity.get(&entry.session_id)) == Some(IdleState::Waiting)
}

const ON_HOLD_RANK: u8 = 6;

pub(crate) struct Marks<'a> {
    pub(crate) favorites: &'a Favorites,
    pub(crate) important: &'a ImportantSessions,
    pub(crate) on_hold: &'a OnHoldSessions,
    pub(crate) order: &'a ManualOrder,
}

pub(crate) fn session_indices(
    key: &TabKey,
    entries: &[SessionEntry],
    marks: &Marks,
    activity: &ActivityMap,
    dismissed: &Dismissed,
    visible: &dyn Fn(&SessionEntry) -> bool,
) -> Vec<usize> {
    let Marks {
        favorites,
        important,
        on_hold,
        order,
    } = *marks;
    let manual_position: HashMap<&str, usize> = order
        .ids(&key.storage_key())
        .iter()
        .enumerate()
        .rev()
        .map(|(position, id)| (id.as_str(), position))
        .collect();
    let mut indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| visible(entry))
        .filter(|(_, entry)| match key {
            TabKey::All => true,
            TabKey::Favorites => favorites.contains_entry(entry),
            TabKey::Active => entry_is_active(entry, activity, dismissed),
            TabKey::Dir(cwd) => &entry.cwd == cwd,
        })
        .map(|(index, _)| index)
        .collect();
    indices.sort_by_key(|&index| {
        let entry = &entries[index];
        let rank = activity::attention_rank(entry, activity.get(&entry.session_id));
        let needs_you = *key == TabKey::Active && rank == 0;
        let waits_on_others = *key == TabKey::Active && is_waiting(entry, activity);
        let attention = match key {
            TabKey::Active if on_hold.contains_entry(entry) => ON_HOLD_RANK,
            TabKey::Active => rank,
            _ => 0,
        };
        (
            !needs_you,
            waits_on_others,
            !important.contains_entry(entry),
            !favorites.contains_entry(entry),
            !entry_is_active(entry, activity, dismissed),
            manual_position
                .get(entry.session_id.as_str())
                .map_or(usize::MAX, |&position| position),
            attention,
        )
    });
    indices
}

fn directory_labels(directories: &[&str]) -> Vec<String> {
    let components: Vec<Vec<&str>> = directories
        .iter()
        .map(|dir| Path::new(dir).iter().filter_map(|c| c.to_str()).collect())
        .collect();
    let mut depth = vec![1usize; directories.len()];
    loop {
        let labels: Vec<String> = components
            .iter()
            .zip(&depth)
            .zip(directories)
            .map(|((parts, &depth), dir)| label_at_depth(parts, depth, dir))
            .collect();
        let mut by_label: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, label) in labels.iter().enumerate() {
            by_label.entry(label).or_default().push(index);
        }
        let mut deepened = false;
        for indices in by_label.values().filter(|indices| indices.len() > 1) {
            for &index in indices {
                if depth[index] < components[index].len() {
                    depth[index] += 1;
                    deepened = true;
                }
            }
        }
        if !deepened {
            return labels;
        }
    }
}

fn label_at_depth(parts: &[&str], depth: usize, dir: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if depth == 1 && !home.is_empty() && dir == home {
        return "~".to_owned();
    }
    let meaningful: Vec<&str> = parts.iter().copied().filter(|p| *p != "/").collect();
    if meaningful.is_empty() {
        return "/".to_owned();
    }
    let start = meaningful.len().saturating_sub(depth);
    meaningful[start..].join("/")
}

fn tab_width(tab: &Tab) -> usize {
    tab.label.chars().count() + TAB_PADDING
}

pub(crate) fn visible_directory_range(
    directory_tabs: &[Tab],
    anchor: usize,
    available: usize,
) -> Range<usize> {
    if directory_tabs.is_empty() {
        return 0..0;
    }
    let anchor = anchor.min(directory_tabs.len() - 1);
    let widths: Vec<usize> = directory_tabs.iter().map(tab_width).collect();
    let budget = available.saturating_sub(2 * OVERFLOW_MARKER_WIDTH);
    let mut start = anchor;
    let mut used = widths[anchor];
    while start > 0 && used + TAB_SEPARATOR + widths[start - 1] <= budget {
        start -= 1;
        used += TAB_SEPARATOR + widths[start];
    }
    let mut end = anchor + 1;
    while end < widths.len() && used + TAB_SEPARATOR + widths[end] <= budget {
        used += TAB_SEPARATOR + widths[end];
        end += 1;
    }
    if start == 0 && end == widths.len() {
        let total: usize = widths.iter().sum::<usize>() + TAB_SEPARATOR * (widths.len() - 1);
        if total <= available {
            return 0..widths.len();
        }
    }
    start..end
}

pub(crate) fn render_bar(
    tabs: &[Tab],
    active: &TabKey,
    width: usize,
    bar_focused: bool,
) -> Line<'static> {
    let pinned = &tabs[..PINNED_TABS.min(tabs.len())];
    let directories = tabs.get(PINNED_TABS..).unwrap_or(&[]);
    let pinned_width: usize = pinned.iter().map(|t| tab_width(t) + TAB_SEPARATOR).sum();
    if pinned_width > width {
        return narrow_bar(tabs, active, bar_focused);
    }
    let anchor = directories
        .iter()
        .position(|tab| &tab.key == active)
        .unwrap_or(0);
    let range = visible_directory_range(directories, anchor, width.saturating_sub(pinned_width));
    let mut spans = Vec::new();
    for tab in pinned {
        spans.push(tab_span(tab, active, bar_focused));
        spans.push(Span::raw(" "));
    }
    if range.start > 0 {
        spans.push(Span::styled(
            format!("‹{} ", range.start),
            theme::tab_overflow(),
        ));
    }
    for tab in &directories[range.clone()] {
        spans.push(tab_span(tab, active, bar_focused));
        spans.push(Span::raw(" "));
    }
    if range.end < directories.len() {
        spans.push(Span::styled(
            format!("{}›", directories.len() - range.end),
            theme::tab_overflow(),
        ));
    }
    Line::from(spans)
}

fn narrow_bar(tabs: &[Tab], active: &TabKey, bar_focused: bool) -> Line<'static> {
    let position = tabs.iter().position(|tab| &tab.key == active).unwrap_or(0);
    let mut spans = Vec::new();
    if let Some(tab) = tabs.get(position) {
        spans.push(tab_span(tab, active, bar_focused));
    }
    spans.push(Span::styled(
        format!(" {}/{} ‹ ›", position + 1, tabs.len()),
        theme::tab_overflow(),
    ));
    Line::from(spans)
}

fn tab_span(tab: &Tab, active: &TabKey, bar_focused: bool) -> Span<'static> {
    let is_active = &tab.key == active;
    let style: Style = if is_active && bar_focused {
        theme::tab_focused()
    } else if is_active {
        theme::tab_active()
    } else if tab.key == TabKey::Favorites {
        theme::tab_favorites_inactive()
    } else if tab.key == TabKey::Active {
        theme::tab_activity_inactive()
    } else {
        theme::tab_inactive()
    };
    let marker = if is_active && bar_focused {
        FOCUS_MARKER
    } else {
        " "
    };
    Span::styled(format!("{marker}{} ", tab.label), style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::entry::TitleSource;
    use std::{path::PathBuf, time::UNIX_EPOCH};

    fn entry(id: &str, cwd: &str) -> SessionEntry {
        SessionEntry {
            path: PathBuf::from(format!("/p/{id}.jsonl")),
            session_id: id.to_owned(),
            cwd: cwd.to_owned(),
            title: id.to_owned(),
            title_source: TitleSource::Prompt,
            last_prompt: None,
            last_used: UNIX_EPOCH,
            live: None,
            ..SessionEntry::stub()
        }
    }

    #[test]
    fn window_keeps_the_active_tab_visible_when_the_bar_overflows() {
        let entries: Vec<SessionEntry> = (0..30)
            .map(|i| entry(&i.to_string(), &format!("/w/project-{i}")))
            .collect();
        let tabs = build_tabs(
            &entries,
            &ActivityMap::new(),
            &Dismissed::default(),
            &FavoriteDirs::default(),
            &|_| true,
        );
        let directories = &tabs[PINNED_TABS..];
        for anchor in [0, 15, 29] {
            let range = visible_directory_range(directories, anchor, 60);
            assert!(range.contains(&anchor));
            assert!(range.len() < directories.len());
        }
    }

    #[test]
    fn starred_sessions_sit_above_the_rest_but_below_important_ones() {
        let entries = [
            entry("new", "/w"),
            entry("starred", "/w"),
            entry("old", "/w"),
            entry("important", "/w"),
        ];
        let dir = std::env::temp_dir().join(format!("ccview-star-order-{}", std::process::id()));
        let mut favorites = Favorites::load(dir.join("f.json"));
        favorites.toggle("starred").unwrap();
        let mut important = ImportantSessions::load(dir.join("i.json"));
        important.toggle_entry(&entries[3]).unwrap();
        let rows = session_indices(
            &TabKey::All,
            &entries,
            &Marks {
                favorites: &favorites,
                important: &important,
                on_hold: &OnHoldSessions::default(),
                order: &ManualOrder::default(),
            },
            &ActivityMap::new(),
            &Dismissed::default(),
            &|_| true,
        );
        let ids: Vec<&str> = rows
            .iter()
            .map(|&i| entries[i].session_id.as_str())
            .collect();
        assert_eq!(ids, ["important", "starred", "new", "old"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_sessions_sit_above_inactive_ones_in_every_tab_even_when_the_inactive_one_is_newer() {
        use crate::session::activity::{Activity, ActivityState};
        let entries = [
            entry("newer-inactive", "/w"),
            entry("active", "/w"),
            entry("older-inactive", "/w"),
        ];
        let mut activity = ActivityMap::new();
        activity.insert(
            "active".to_owned(),
            Activity {
                state: ActivityState::Idle,
                background: false,
                attach_id: None,
                agents: Vec::new(),
                last_activity: None,
            },
        );
        let dir = std::env::temp_dir().join(format!("ccview-active-order-{}", std::process::id()));
        let rows = session_indices(
            &TabKey::All,
            &entries,
            &Marks {
                favorites: &Favorites::load(dir.join("f.json")),
                important: &ImportantSessions::default(),
                on_hold: &OnHoldSessions::default(),
                order: &ManualOrder::default(),
            },
            &activity,
            &Dismissed::default(),
            &|_| true,
        );
        let ids: Vec<&str> = rows
            .iter()
            .map(|&i| entries[i].session_id.as_str())
            .collect();
        assert_eq!(ids, ["active", "newer-inactive", "older-inactive"]);
    }

    #[test]
    fn active_tab_ranks_needs_you_then_important_then_starred_then_the_rest() {
        use crate::session::activity::{Activity, ActivityState};
        let entries = [
            entry("plain-busy", "/w"),
            entry("starred-idle", "/w"),
            entry("important-idle", "/w"),
            entry("blocked", "/w"),
        ];
        let mut activity = ActivityMap::new();
        for (id, state) in [
            ("plain-busy", ActivityState::Busy),
            ("starred-idle", ActivityState::Idle),
            ("important-idle", ActivityState::Idle),
            ("blocked", ActivityState::Blocked),
        ] {
            activity.insert(
                id.to_owned(),
                Activity {
                    state,
                    background: false,
                    attach_id: None,
                    agents: Vec::new(),
                    last_activity: None,
                },
            );
        }
        let dir = std::env::temp_dir().join(format!("ccview-rank-order-{}", std::process::id()));
        let mut favorites = Favorites::load(dir.join("f.json"));
        favorites.toggle("starred-idle").unwrap();
        let mut important = ImportantSessions::load(dir.join("i.json"));
        important.toggle_entry(&entries[2]).unwrap();
        let ids = |key: &TabKey| -> Vec<&str> {
            session_indices(
                key,
                &entries,
                &Marks {
                    favorites: &favorites,
                    important: &important,
                    on_hold: &OnHoldSessions::default(),
                    order: &ManualOrder::default(),
                },
                &activity,
                &Dismissed::default(),
                &|_| true,
            )
            .iter()
            .map(|&i| entries[i].session_id.as_str())
            .collect()
        };
        assert_eq!(
            ids(&TabKey::Active),
            ["blocked", "important-idle", "starred-idle", "plain-busy"]
        );
        assert_eq!(
            ids(&TabKey::Dir("/w".to_owned())),
            ["important-idle", "starred-idle", "plain-busy", "blocked"]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn on_hold_sinks_below_idle_in_active_but_never_hides_a_blocked_session() {
        use crate::session::activity::{Activity, ActivityState};
        let entries = [
            entry("held-idle", "/w"),
            entry("plain-idle", "/w"),
            entry("held-blocked", "/w"),
            entry("plain-busy", "/w"),
        ];
        let mut activity = ActivityMap::new();
        for (id, state) in [
            ("held-idle", ActivityState::Idle),
            ("plain-idle", ActivityState::Idle),
            ("held-blocked", ActivityState::Blocked),
            ("plain-busy", ActivityState::Busy),
        ] {
            activity.insert(
                id.to_owned(),
                Activity {
                    state,
                    background: false,
                    attach_id: None,
                    agents: Vec::new(),
                    last_activity: None,
                },
            );
        }
        let dir = std::env::temp_dir().join(format!("ccview-hold-order-{}", std::process::id()));
        let favorites = Favorites::load(dir.join("f.json"));
        let mut on_hold = OnHoldSessions::load(dir.join("h.json"));
        on_hold.toggle_entry(&entries[0]).unwrap();
        on_hold.toggle_entry(&entries[2]).unwrap();
        let ids = |key: &TabKey| -> Vec<&str> {
            session_indices(
                key,
                &entries,
                &Marks {
                    favorites: &favorites,
                    important: &ImportantSessions::default(),
                    on_hold: &on_hold,
                    order: &ManualOrder::default(),
                },
                &activity,
                &Dismissed::default(),
                &|_| true,
            )
            .iter()
            .map(|&i| entries[i].session_id.as_str())
            .collect()
        };
        assert_eq!(
            ids(&TabKey::Active),
            ["held-blocked", "plain-busy", "plain-idle", "held-idle"]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_idle_session_asking_you_ranks_after_blocked_and_before_busy_and_sinks_when_held() {
        use crate::session::activity::{Activity, ActivityState};
        let mut entries = [
            entry("plain-idle", "/w"),
            entry("busy", "/w"),
            entry("busy-asks", "/w"),
            entry("asks", "/w"),
            entry("held-asks", "/w"),
            entry("blocked", "/w"),
        ];
        for index in [2, 3, 4] {
            entries[index].asks_user = true;
        }
        let mut activity = ActivityMap::new();
        for (id, state) in [
            ("plain-idle", ActivityState::Idle),
            ("busy", ActivityState::Busy),
            ("busy-asks", ActivityState::Busy),
            ("asks", ActivityState::Idle),
            ("held-asks", ActivityState::Idle),
            ("blocked", ActivityState::Blocked),
        ] {
            activity.insert(id.to_owned(), Activity::new(state));
        }
        let dir = std::env::temp_dir().join(format!("ccview-asks-order-{}", std::process::id()));
        let favorites = Favorites::load(dir.join("f.json"));
        let mut on_hold = OnHoldSessions::load(dir.join("h.json"));
        on_hold.toggle_entry(&entries[4]).unwrap();
        let ids: Vec<&str> = session_indices(
            &TabKey::Active,
            &entries,
            &Marks {
                favorites: &favorites,
                important: &ImportantSessions::default(),
                on_hold: &on_hold,
                order: &ManualOrder::default(),
            },
            &activity,
            &Dismissed::default(),
            &|_| true,
        )
        .iter()
        .map(|&i| entries[i].session_id.as_str())
        .collect();
        assert_eq!(
            ids,
            [
                "blocked",
                "asks",
                "busy",
                "busy-asks",
                "plain-idle",
                "held-asks"
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_tab_puts_sessions_only_waiting_on_others_below_work_and_leaves_done_sessions_out() {
        use crate::session::{
            activity::{Activity, ActivityState},
            entry::DodSummary,
        };
        let waiting_on_review = DodSummary {
            waits: 1,
            wait_label: Some("Platform".to_owned()),
            file_open: 1,
            closing: true,
            ..DodSummary::default()
        };
        let mut entries = [
            entry("waiting", "/w"),
            entry("done", "/w"),
            entry("busy", "/w"),
            entry("wait-with-open-item", "/w"),
            entry("wait-not-closing", "/w"),
            entry("idle", "/w"),
            entry("done-not-closing", "/w"),
        ];
        entries[6].dod = Some(DodSummary::default());
        entries[0].dod = Some(waiting_on_review.clone());
        entries[1].dod = Some(DodSummary {
            closing: true,
            ..DodSummary::default()
        });
        entries[3].dod = Some(DodSummary {
            open: 1,
            unchecked: 1,
            file_open: 2,
            ..waiting_on_review.clone()
        });
        entries[4].dod = Some(DodSummary {
            closing: false,
            ..waiting_on_review
        });
        let mut activity = ActivityMap::new();
        for entry in &entries {
            let state = if entry.session_id == "busy" {
                ActivityState::Busy
            } else {
                ActivityState::Idle
            };
            activity.insert(entry.session_id.clone(), Activity::new(state));
        }
        let dir = std::env::temp_dir().join(format!("ccview-waiting-{}", std::process::id()));
        let mut important = ImportantSessions::load(dir.join("i.json"));
        important.toggle_entry(&entries[0]).unwrap();
        let ids: Vec<&str> = session_indices(
            &TabKey::Active,
            &entries,
            &Marks {
                favorites: &Favorites::load(dir.join("f.json")),
                important: &important,
                on_hold: &OnHoldSessions::default(),
                order: &ManualOrder::default(),
            },
            &activity,
            &Dismissed::default(),
            &|_| true,
        )
        .iter()
        .map(|&i| entries[i].session_id.as_str())
        .collect();
        assert_eq!(
            ids,
            [
                "wait-with-open-item",
                "busy",
                "wait-not-closing",
                "idle",
                "done-not-closing",
                "waiting"
            ]
        );
        let labels: Vec<String> = build_tabs(
            &entries,
            &activity,
            &Dismissed::default(),
            &FavoriteDirs::default(),
            &|_| true,
        )
        .into_iter()
        .map(|tab| tab.label)
        .collect();
        assert_eq!(labels[2], "Active 5 · 1 waiting");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_tab_lists_every_running_session_with_blocked_first_then_busy_then_idle() {
        use crate::session::activity::RunningAgent;
        use crate::session::activity::{Activity, ActivityState};
        let entries = [
            entry("idle", "/w"),
            entry("busy", "/w"),
            entry("blocked", "/w"),
            entry("agents", "/w"),
            entry("closed", "/w"),
        ];
        let mut activity = ActivityMap::new();
        let mut put = |id: &str, state: ActivityState, agents: usize| {
            activity.insert(
                id.to_owned(),
                Activity {
                    state,
                    background: false,
                    attach_id: None,
                    agents: (0..agents)
                        .map(|_| RunningAgent {
                            agent_type: "explore".into(),
                            description: String::new(),
                            quiet: None,
                        })
                        .collect(),
                    last_activity: None,
                },
            );
        };
        put("idle", ActivityState::Idle, 0);
        put("busy", ActivityState::Busy, 0);
        put("blocked", ActivityState::Blocked, 0);
        put("agents", ActivityState::Idle, 2);
        let favorites = Favorites::load(
            std::env::temp_dir().join(format!("ccview-tabs-{}/f.json", std::process::id())),
        );
        let rows = session_indices(
            &TabKey::Active,
            &entries,
            &Marks {
                favorites: &favorites,
                important: &ImportantSessions::default(),
                on_hold: &OnHoldSessions::default(),
                order: &ManualOrder::default(),
            },
            &activity,
            &Dismissed::default(),
            &|_| true,
        );
        let ids: Vec<&str> = rows
            .iter()
            .map(|&i| entries[i].session_id.as_str())
            .collect();
        assert_eq!(ids, ["blocked", "busy", "agents", "idle"]);
        let labels: Vec<String> = build_tabs(
            &entries,
            &activity,
            &Dismissed::default(),
            &FavoriteDirs::default(),
            &|_| true,
        )
        .into_iter()
        .map(|t| t.label)
        .collect();
        assert_eq!(labels[2], "Active 4");
    }
}
