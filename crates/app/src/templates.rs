//! Saved workspaces: which sessions a tab holds and how they are split, so
//! the tab can be opened again later, like Termius' workspace templates.
//!
//! A plan is kept as short text in the settings table:
//! `h12` is host 12, `l` a local terminal, and `r[0.5:h1,0.5:h2]` (a row)
//! or `c[...]` (a column) a split with each child's share.

use hexa_store::Store;

/// Where saved templates live: one setting each, `name\tplan`.
const TEMPLATE_PREFIX: &str = "workspace.template.";
/// Tabs closed lately, newest first, one `name\tplan` per line.
const CLOSED_KEY: &str = "workspace.closed";
const CLOSED_KEEP: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Host(i64),
    Local,
    Split {
        row: bool,
        sizes: Vec<f32>,
        children: Vec<Plan>,
    },
}

impl Plan {
    /// Every session in it, left to right and top to bottom.
    pub fn leaves(&self) -> Vec<&Plan> {
        match self {
            Plan::Split { children, .. } => children.iter().flat_map(Plan::leaves).collect(),
            leaf => vec![leaf],
        }
    }

    pub fn encode(&self) -> String {
        match self {
            Plan::Host(id) => format!("h{id}"),
            Plan::Local => "l".into(),
            Plan::Split {
                row,
                sizes,
                children,
            } => {
                let items: Vec<String> = sizes
                    .iter()
                    .zip(children)
                    .map(|(size, child)| format!("{size}:{}", child.encode()))
                    .collect();
                format!("{}[{}]", if *row { 'r' } else { 'c' }, items.join(","))
            }
        }
    }

    pub fn decode(text: &str) -> Option<Plan> {
        let (plan, rest) = parse(text.trim())?;
        rest.is_empty().then_some(plan)
    }

    /// Drops the leaves `keep` turns down; a split left with one child
    /// becomes that child, and the shares are spread again.
    pub fn prune(self, keep: &mut impl FnMut(&Plan) -> bool) -> Option<Plan> {
        match self {
            Plan::Split {
                row,
                sizes,
                children,
            } => {
                let kept: Vec<(f32, Plan)> = sizes
                    .into_iter()
                    .zip(children)
                    .filter_map(|(size, child)| child.prune(keep).map(|c| (size, c)))
                    .collect();
                match kept.len() {
                    0 => None,
                    1 => kept.into_iter().next().map(|(_, c)| c),
                    _ => {
                        let total: f32 = kept.iter().map(|(s, _)| *s).sum();
                        let (sizes, children) = kept
                            .into_iter()
                            .map(|(s, c)| (if total > 0. { s / total } else { 0. }, c))
                            .unzip();
                        Some(Plan::Split {
                            row,
                            sizes,
                            children,
                        })
                    }
                }
            }
            leaf => keep(&leaf).then_some(leaf),
        }
    }
}

fn parse(text: &str) -> Option<(Plan, &str)> {
    if let Some(rest) = text.strip_prefix('l') {
        return Some((Plan::Local, rest));
    }
    if let Some(rest) = text.strip_prefix('h') {
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '-')
            .unwrap_or(rest.len());
        let id = rest[..end].parse().ok()?;
        return Some((Plan::Host(id), &rest[end..]));
    }
    let row = match text.chars().next()? {
        'r' => true,
        'c' => false,
        _ => return None,
    };
    let mut rest = text[1..].strip_prefix('[')?;
    let mut sizes = Vec::new();
    let mut children = Vec::new();
    loop {
        let colon = rest.find(':')?;
        sizes.push(rest[..colon].parse::<f32>().ok()?);
        let (child, after) = parse(&rest[colon + 1..])?;
        children.push(child);
        if let Some(after) = after.strip_prefix(',') {
            rest = after;
        } else {
            rest = after.strip_prefix(']')?;
            break;
        }
    }
    if children.len() < 2 {
        return None;
    }
    Some((
        Plan::Split {
            row,
            sizes,
            children,
        },
        rest,
    ))
}

/// A saved workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    /// The setting it is stored under; empty for a closed tab.
    pub key: String,
    pub name: String,
    pub plan: Plan,
}

fn split_entry(text: &str) -> Option<(String, Plan)> {
    let (name, plan) = text.split_once('\t')?;
    Some((name.to_string(), Plan::decode(plan)?))
}

pub fn templates(store: &Store) -> Vec<Template> {
    let mut out: Vec<Template> = store
        .settings_with_prefix(TEMPLATE_PREFIX)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, value)| {
            let (name, plan) = split_entry(&value)?;
            Some(Template { key, name, plan })
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

pub fn save_template(store: &Store, name: &str, plan: &Plan) -> anyhow::Result<()> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let key = format!("{TEMPLATE_PREFIX}{stamp:016}");
    let name = name.replace(['\t', '\n'], " ");
    store.set_setting(&key, Some(&format!("{name}\t{}", plan.encode())))
}

/// Gives a saved template a new name; its place in the list stays.
pub fn rename_template(store: &Store, key: &str, name: &str) -> anyhow::Result<()> {
    let Some(plan) = store
        .setting(key)?
        .as_deref()
        .and_then(split_entry)
        .map(|(_, plan)| plan)
    else {
        anyhow::bail!("this template no longer exists");
    };
    let name = name.replace(['\t', '\n'], " ");
    store.set_setting(key, Some(&format!("{name}\t{}", plan.encode())))
}

pub fn delete_template(store: &Store, key: &str) -> anyhow::Result<()> {
    store.set_setting(key, None)
}

/// Remembers a closed tab for Restore.
pub fn push_closed(store: &Store, name: &str, plan: &Plan) {
    let name = name.replace(['\t', '\n'], " ");
    let mut lines = vec![format!("{name}\t{}", plan.encode())];
    if let Ok(Some(old)) = store.setting(CLOSED_KEY) {
        lines.extend(old.lines().map(String::from).take(CLOSED_KEEP - 1));
    }
    let _ = store.set_setting(CLOSED_KEY, Some(&lines.join("\n")));
}

pub fn has_closed(store: &Store) -> bool {
    store
        .setting(CLOSED_KEY)
        .ok()
        .flatten()
        .is_some_and(|text| text.lines().any(|l| split_entry(l).is_some()))
}

/// Takes the tab closed last off the list.
pub fn pop_closed(store: &Store) -> Option<(String, Plan)> {
    let text = store.setting(CLOSED_KEY).ok().flatten()?;
    let mut lines = text.lines();
    let mut found = None;
    for line in lines.by_ref() {
        if let Some(entry) = split_entry(line) {
            found = Some(entry);
            break;
        }
    }
    let rest: Vec<&str> = lines.collect();
    let _ = store.set_setting(
        CLOSED_KEY,
        (!rest.is_empty()).then(|| rest.join("\n")).as_deref(),
    );
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_round_trip_through_text() {
        let plan = Plan::Split {
            row: true,
            sizes: vec![0.5, 0.5],
            children: vec![
                Plan::Host(12),
                Plan::Split {
                    row: false,
                    sizes: vec![0.25, 0.75],
                    children: vec![Plan::Local, Plan::Host(3)],
                },
            ],
        };
        let text = plan.encode();
        assert_eq!(text, "r[0.5:h12,0.5:c[0.25:l,0.75:h3]]");
        assert_eq!(Plan::decode(&text), Some(plan));
        assert_eq!(Plan::decode("h7"), Some(Plan::Host(7)));
        assert_eq!(Plan::decode("r[1:h1]"), None);
        assert_eq!(Plan::decode("x"), None);
    }

    #[test]
    fn pruning_collapses_and_reshares() {
        let plan = Plan::decode("r[0.5:h1,0.25:h2,0.25:h3]").unwrap();
        let pruned = plan.prune(&mut |p| *p != Plan::Host(1)).unwrap();
        assert_eq!(pruned, Plan::decode("r[0.5:h2,0.5:h3]").unwrap());
        let one = Plan::decode("c[0.5:h1,0.5:h2]")
            .unwrap()
            .prune(&mut |p| *p == Plan::Host(2));
        assert_eq!(one, Some(Plan::Host(2)));
    }
}
