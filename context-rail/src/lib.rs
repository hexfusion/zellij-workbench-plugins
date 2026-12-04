//! Pure model for the context rail: the effort tree workbench reports, and how
//! it flattens into selectable rows. Nothing here touches zellij, so it is
//! tested on the host target.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Default, Deserialize, Clone, Debug, PartialEq)]
pub struct Member {
    #[serde(default)]
    pub tab: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub issue: String,
    #[serde(default)]
    pub note: String,
}

impl Member {
    pub fn dormant(&self) -> bool {
        self.state == "dormant"
    }
}

#[derive(Default, Deserialize, Clone, Debug)]
pub struct Stream {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub issue: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub awake: usize,
    #[serde(default)]
    pub dormant: usize,
    #[serde(default)]
    pub members: Vec<Member>,
}

/// One instance's tree, as `workbench stream list <instance> --json` emits it.
#[derive(Default, Deserialize, Clone, Debug)]
pub struct Tree {
    #[serde(default)]
    pub instance: String,
    #[serde(default)]
    pub director: Option<Member>,
    #[serde(default)]
    pub streams: Vec<Stream>,
}

/// A selectable thing in the rail.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Director { tab: String },
    Stream { name: String, awake: usize, managed: bool },
    Member { stream: String, tab: String, role: String, dormant: bool },
}

/// Something the rail can ask workbench to do. Each needs a confirmation.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Wake a dormant worker.
    Summon { stream: String, specialist: String },
    /// Put an awake worker to sleep.
    Dismiss { tab: String },
    /// Expand a workstream: wake its manager.
    Open { stream: String },
    /// Contract a workstream: dismiss its workers and manager.
    Close { stream: String },
}

impl Action {
    pub fn label(&self) -> String {
        match self {
            Action::Summon { specialist, .. } => format!("wake {specialist}?"),
            Action::Dismiss { tab } => format!("dismiss {}?", short(tab)),
            Action::Open { stream } => format!("expand {stream}?"),
            Action::Close { stream } => format!("contract {stream}?"),
        }
    }

    /// The workbench argv for this action.
    pub fn argv(&self, instance: &str) -> Vec<String> {
        let v: Vec<&str> = match self {
            Action::Summon { stream, specialist } => vec!["workbench", "summon", instance, stream, specialist],
            Action::Dismiss { tab } => vec!["workbench", "dismiss", instance, tab],
            Action::Open { stream } => vec!["workbench", "stream", "open", instance, stream],
            Action::Close { stream } => vec!["workbench", "stream", "close", instance, stream],
        };
        v.into_iter().map(str::to_owned).collect()
    }
}

/// What activating an item does.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Goto(String),
    Toggle(String),
    Ask(Action),
    Nothing,
}

/// The tab's name without its `<stream>.` prefix.
pub fn short(tab: &str) -> &str {
    tab.split_once('.').map_or(tab, |(_, rest)| rest)
}

impl Item {
    /// Left click or Enter: go there, or fold/unfold. A dormant session has no
    /// tab to go to, so it offers to wake instead.
    pub fn primary(&self) -> Outcome {
        match self {
            Item::Director { tab } => Outcome::Goto(tab.clone()),
            Item::Stream { name, .. } => Outcome::Toggle(name.clone()),
            Item::Member { dormant: false, tab, .. } => Outcome::Goto(tab.clone()),
            Item::Member { .. } => self.secondary(),
        }
    }

    /// Right click or `a`: the expand/contract action for this item.
    pub fn secondary(&self) -> Outcome {
        match self {
            Item::Director { .. } => Outcome::Nothing,
            // Only a workstream with a summoned manager can be opened or closed
            // as a whole; a hand-configured group has nothing to contract.
            Item::Stream { managed: false, .. } => Outcome::Nothing,
            Item::Stream { name, awake, .. } => Outcome::Ask(if *awake > 0 {
                Action::Close { stream: name.clone() }
            } else {
                Action::Open { stream: name.clone() }
            }),
            Item::Member { stream, role, dormant, tab } => match (role.as_str(), *dormant) {
                ("manager", true) => Outcome::Ask(Action::Open { stream: stream.clone() }),
                ("manager", false) => Outcome::Ask(Action::Close { stream: stream.clone() }),
                ("worker", true) => Outcome::Ask(Action::Summon {
                    stream: stream.clone(),
                    specialist: short(tab).to_owned(),
                }),
                ("worker", false) => Outcome::Ask(Action::Dismiss { tab: tab.clone() }),
                _ => Outcome::Nothing,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    /// A workstream heading.
    Stream,
    /// An awake session.
    Awake,
    /// A session that was registered but is not running.
    Stopped,
    /// A dormant session.
    Dormant,
    /// Secondary text: issue keys, titles, status notes.
    Dim,
}

/// One rendered line. `item` indexes into the item list when the line belongs
/// to something selectable.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub text: String,
    pub style: Style,
    pub item: Option<usize>,
    /// True for the line of the tab the user is currently in.
    pub focused: bool,
}

fn member_style(m: &Member) -> Style {
    match m.state.as_str() {
        "live" => Style::Awake,
        "dormant" => Style::Dormant,
        _ => Style::Stopped,
    }
}

fn dot(style: Style) -> char {
    match style {
        Style::Awake => '\u{25cf}',
        Style::Dormant => '\u{25cc}',
        _ => '\u{25cb}',
    }
}

/// Whether a stream shows its members: the user's explicit choice if they made
/// one, otherwise only the stream the user is currently working in.
pub fn expanded(stream: &Stream, focused: &str, overrides: &BTreeMap<String, bool>) -> bool {
    overrides
        .get(&stream.name)
        .copied()
        .unwrap_or_else(|| stream.members.iter().any(|m| m.tab == focused))
}

/// What the user has asked the rail to narrow down to.
#[derive(Default, Clone, Debug)]
pub struct Filter {
    /// Case-insensitive text matched against names, issue keys, titles and notes.
    pub text: String,
    /// Hide dormant sessions and workstreams with nothing awake.
    pub awake_only: bool,
}

impl Filter {
    pub fn active(&self) -> bool {
        !self.text.is_empty() || self.awake_only
    }

    fn hit(&self, fields: &[&str]) -> bool {
        let needle = self.text.to_lowercase();
        fields.iter().any(|f| f.to_lowercase().contains(&needle))
    }

    /// The members of a stream to show, or None when the stream is filtered
    /// out. A text match on the stream itself keeps all of its members; a match
    /// on a member keeps just the matching ones.
    fn members<'a>(&self, s: &'a Stream) -> Option<Vec<&'a Member>> {
        let mut ms: Vec<&Member> = s.members.iter().filter(|m| !(self.awake_only && m.dormant())).collect();
        if self.awake_only && ms.is_empty() {
            return None;
        }
        if self.text.is_empty() || self.hit(&[&s.name, &s.issue, &s.title]) {
            return Some(ms);
        }
        ms.retain(|m| self.hit(&[&m.tab, &m.issue, &m.note]));
        if ms.is_empty() {
            None
        } else {
            Some(ms)
        }
    }
}

/// Flatten the tree into rows and the items they belong to.
pub fn build(
    tree: &Tree,
    focused: &str,
    overrides: &BTreeMap<String, bool>,
    filter: &Filter,
) -> (Vec<Row>, Vec<Item>) {
    let mut rows = Vec::new();
    let mut items = Vec::new();

    if let Some(d) = &tree.director {
        let style = member_style(d);
        items.push(Item::Director { tab: d.tab.clone() });
        let item = Some(items.len() - 1);
        rows.push(Row { text: format!("{} {}", dot(style), d.tab), style, item, focused: d.tab == focused });
        if !d.note.is_empty() {
            rows.push(Row { text: format!("  {}", d.note), style: Style::Dim, item, focused: false });
        }
    }

    for s in &tree.streams {
        let Some(members) = filter.members(s) else { continue };
        // A text search unfolds what it finds; otherwise the fold state rules.
        let open = !filter.text.is_empty() || expanded(s, focused, overrides);
        let managed = s.members.iter().any(|m| m.role == "manager");
        items.push(Item::Stream { name: s.name.clone(), awake: s.awake, managed });
        let item = Some(items.len() - 1);
        let arrow = if open { '\u{25be}' } else { '\u{25b8}' };
        rows.push(Row {
            text: format!("{arrow} {}  {}/{}", s.name, s.awake, s.awake + s.dormant),
            style: Style::Stream,
            item,
            focused: false,
        });
        let sub = [s.issue.as_str(), s.title.as_str()]
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        if !sub.is_empty() {
            rows.push(Row { text: format!("  {sub}"), style: Style::Dim, item, focused: false });
        }
        if !open {
            continue;
        }
        for m in members {
            let style = member_style(m);
            items.push(Item::Member {
                stream: s.name.clone(),
                tab: m.tab.clone(),
                role: m.role.clone(),
                dormant: m.dormant(),
            });
            let item = Some(items.len() - 1);
            let name = m.tab.strip_prefix(&format!("{}.", s.name)).unwrap_or(&m.tab);
            // The manager's issue is the stream's root, already shown above.
            let issue = if m.issue.is_empty() || m.role == "manager" {
                String::new()
            } else {
                format!("  {}", m.issue)
            };
            rows.push(Row {
                text: format!("  {} {name}{issue}", dot(style)),
                style,
                item,
                focused: m.tab == focused,
            });
            if !m.note.is_empty() {
                rows.push(Row { text: format!("      {}", m.note), style: Style::Dim, item, focused: false });
            }
        }
    }
    (rows, items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[{
      "instance": "demo",
      "director": {"tab": "director", "role": "director", "state": "live"},
      "streams": [
        {"name": "ai-grid", "awake": 1, "dormant": 0,
         "members": [{"tab": "ai-grid.manager", "role": "tab", "state": "not started"}]},
        {"name": "omni-poc", "issue": "INFERENG-123", "title": "vllm-omni PoC", "awake": 2, "dormant": 1,
         "members": [
           {"tab": "omni-poc.manager", "role": "manager", "state": "live", "issue": "INFERENG-123", "note": "2 of 5 in flight"},
           {"tab": "omni-poc.rust-expert", "role": "worker", "state": "live", "issue": "INFERENG-131"},
           {"tab": "omni-poc.sre-expert", "role": "worker", "state": "dormant", "issue": "INFERENG-132"}
         ]},
        {"name": "batch-gw", "issue": "llm-d/batch-gateway#56", "awake": 0, "dormant": 1,
         "members": [{"tab": "batch-gw.manager", "role": "manager", "state": "dormant"}]}
      ]
    }]"#;

    fn sample() -> Tree {
        serde_json::from_str::<Vec<Tree>>(SAMPLE).unwrap().remove(0)
    }

    fn find<'a>(items: &'a [Item], tab_or_stream: &str) -> &'a Item {
        items
            .iter()
            .find(|i| match i {
                Item::Director { tab } | Item::Member { tab, .. } => tab == tab_or_stream,
                Item::Stream { name, .. } => name == tab_or_stream,
            })
            .unwrap()
    }

    #[test]
    fn only_the_focused_stream_is_expanded_by_default() {
        let (rows, items) = build(&sample(), "omni-poc.rust-expert", &BTreeMap::new(), &Filter::default());
        let members: Vec<_> = items.iter().filter(|i| matches!(i, Item::Member { .. })).collect();
        assert_eq!(members.len(), 3, "only omni-poc's members are listed");
        assert!(rows.iter().any(|r| r.focused && r.text.contains("rust-expert")));
        assert!(rows.iter().any(|r| r.text.starts_with('\u{25b8}') && r.text.contains("batch-gw")));
    }

    #[test]
    fn a_toggle_overrides_the_default_either_way() {
        let mut o = BTreeMap::new();
        o.insert("omni-poc".to_owned(), false);
        o.insert("batch-gw".to_owned(), true);
        let (_, items) = build(&sample(), "omni-poc.manager", &o, &Filter::default());
        assert!(!items.iter().any(|i| matches!(i, Item::Member { stream, .. } if stream == "omni-poc")));
        assert!(items.iter().any(|i| matches!(i, Item::Member { stream, .. } if stream == "batch-gw")));
    }

    #[test]
    fn note_and_issue_lines_belong_to_their_item() {
        let (rows, items) = build(&sample(), "omni-poc.manager", &BTreeMap::new(), &Filter::default());
        let note = rows.iter().find(|r| r.text.contains("2 of 5")).unwrap();
        assert_eq!(items[note.item.unwrap()], *find(&items, "omni-poc.manager"));
        let root = rows.iter().find(|r| r.text.contains("vllm-omni PoC")).unwrap();
        assert_eq!(items[root.item.unwrap()], *find(&items, "omni-poc"));
        // The manager line does not repeat the root key; a worker shows its child key.
        assert!(!rows.iter().any(|r| r.text.contains("manager") && r.text.contains("INFERENG-123")));
        assert!(rows.iter().any(|r| r.text.contains("rust-expert  INFERENG-131")));
    }

    #[test]
    fn text_filter_keeps_matches_and_unfolds_them() {
        let f = Filter { text: "BATCH".into(), awake_only: false };
        let (rows, items) = build(&sample(), "director", &BTreeMap::new(), &f);
        assert!(rows.iter().any(|r| r.text.contains("batch-gw")));
        assert!(!rows.iter().any(|r| r.text.contains("omni-poc")));
        assert!(items.iter().any(|i| matches!(i, Item::Member { tab, .. } if tab == "batch-gw.manager")));

        // A child issue key finds its worker, and only that worker.
        let f = Filter { text: "inferenG-131".into(), awake_only: false };
        let (_, items) = build(&sample(), "director", &BTreeMap::new(), &f);
        let members: Vec<_> = items.iter().filter(|i| matches!(i, Item::Member { .. })).collect();
        assert_eq!(members.len(), 1);
        assert_eq!(*members[0], *find(&items, "omni-poc.rust-expert"));
    }

    #[test]
    fn awake_only_hides_dormant_sessions_and_idle_streams() {
        let mut o = BTreeMap::new();
        o.insert("omni-poc".to_owned(), true);
        let f = Filter { text: String::new(), awake_only: true };
        let (rows, _) = build(&sample(), "director", &o, &f);
        assert!(!rows.iter().any(|r| r.text.contains("batch-gw")), "nothing awake there");
        assert!(!rows.iter().any(|r| r.text.contains("sre-expert")));
        assert!(rows.iter().any(|r| r.text.contains("rust-expert")));
    }

    #[test]
    fn actions_match_what_each_item_is() {
        let mut o = BTreeMap::new();
        o.insert("batch-gw".to_owned(), true);
        let (_, items) = build(&sample(), "omni-poc.manager", &o, &Filter::default());

        assert_eq!(find(&items, "director").primary(), Outcome::Goto("director".into()));
        assert_eq!(find(&items, "director").secondary(), Outcome::Nothing);
        assert_eq!(find(&items, "omni-poc").primary(), Outcome::Toggle("omni-poc".into()));
        assert_eq!(find(&items, "omni-poc").secondary(), Outcome::Ask(Action::Close { stream: "omni-poc".into() }));
        assert_eq!(find(&items, "batch-gw").secondary(), Outcome::Ask(Action::Open { stream: "batch-gw".into() }));
        // A hand-configured group has no summoned manager, so nothing to contract.
        assert_eq!(find(&items, "ai-grid").secondary(), Outcome::Nothing);

        assert_eq!(
            find(&items, "omni-poc.rust-expert").secondary(),
            Outcome::Ask(Action::Dismiss { tab: "omni-poc.rust-expert".into() })
        );
        let wake = Action::Summon { stream: "omni-poc".into(), specialist: "sre-expert".into() };
        // A dormant worker has no tab to jump to, so both gestures offer to wake it.
        assert_eq!(find(&items, "omni-poc.sre-expert").primary(), Outcome::Ask(wake.clone()));
        assert_eq!(wake.argv("demo"), ["workbench", "summon", "demo", "omni-poc", "sre-expert"]);
        assert_eq!(
            find(&items, "batch-gw.manager").primary(),
            Outcome::Ask(Action::Open { stream: "batch-gw".into() })
        );
        assert_eq!(
            Action::Close { stream: "omni-poc".into() }.argv("demo"),
            ["workbench", "stream", "close", "demo", "omni-poc"]
        );
    }
}
