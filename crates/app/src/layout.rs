//! How the sessions of one title-bar tab sit on screen: a tree of splits
//! with one session in each leaf, like Termius' workspaces.

use gpui_kit::{EntityId, SharedString};

/// The smallest share of a split one pane can be dragged down to.
const MIN_SHARE: f32 = 0.1;

/// Where a new session goes next to an existing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    /// Side by side (a row) for left and right, stacked for up and down.
    fn row(self) -> bool {
        matches!(self, Dir::Left | Dir::Right)
    }

    fn before(self) -> bool {
        matches!(self, Dir::Left | Dir::Up)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Leaf(EntityId),
    /// `row`: children side by side; otherwise stacked top to bottom.
    /// `sizes`: each child's share of the split, adding up to 1.
    Split {
        row: bool,
        children: Vec<Layout>,
        sizes: Vec<f32>,
    },
}

type PaneSpans = [(f32, f32); 2];

impl Layout {
    /// Every session, left to right and top to bottom.
    pub fn leaves(&self) -> Vec<EntityId> {
        match self {
            Layout::Leaf(id) => vec![*id],
            Layout::Split { children, .. } => children.iter().flat_map(Layout::leaves).collect(),
        }
    }

    pub fn contains(&self, id: EntityId) -> bool {
        match self {
            Layout::Leaf(leaf) => *leaf == id,
            Layout::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    /// Finds the pane sharing the most of the requested edge of `current`.
    pub fn adjacent_pane(&self, current: EntityId, direction: Dir) -> Option<EntityId> {
        let mut panes = Vec::new();
        self.collect_pane_spans([(0., 1.); 2], &mut panes);
        let source = panes.iter().find(|(id, _)| *id == current)?.1;
        let axis = usize::from(!direction.row());
        let across = 1 - axis;
        let before = direction.before();
        let edge = if before {
            source[axis].0
        } else {
            source[axis].1
        };
        let tolerance = f32::EPSILON * 4.;

        panes
            .into_iter()
            .filter_map(|(id, spans)| {
                let facing = if before { spans[axis].1 } else { spans[axis].0 };
                let overlap =
                    source[across].1.min(spans[across].1) - source[across].0.max(spans[across].0);
                (id != current && (facing - edge).abs() <= tolerance && overlap > tolerance)
                    .then_some((id, overlap))
            })
            .min_by(|(_, first), (_, second)| second.total_cmp(first))
            .map(|(id, _)| id)
    }

    fn collect_pane_spans(&self, spans: PaneSpans, panes: &mut Vec<(EntityId, PaneSpans)>) {
        match self {
            Self::Leaf(id) => panes.push((*id, spans)),
            Self::Split {
                row,
                children,
                sizes,
            } => {
                let axis = usize::from(!*row);
                let (start, end) = spans[axis];
                let mut edge = start;
                for (child, share) in children.iter().zip(sizes) {
                    let next = edge + (end - start) * share;
                    let mut child_spans = spans;
                    child_spans[axis] = (edge, next);
                    child.collect_pane_spans(child_spans, panes);
                    edge = next;
                }
            }
        }
    }

    /// Puts `new` beside `target`, sharing `target`'s space in half. A split
    /// in the same direction gains a sibling, so panes split right stay in
    /// one row.
    pub fn split(&mut self, target: EntityId, new: EntityId, dir: Dir) -> bool {
        match self {
            Layout::Leaf(id) if *id == target => {
                let old = Layout::Leaf(target);
                let added = Layout::Leaf(new);
                let children = if dir.before() {
                    vec![added, old]
                } else {
                    vec![old, added]
                };
                *self = Layout::Split {
                    row: dir.row(),
                    children,
                    sizes: vec![0.5, 0.5],
                };
                true
            }
            Layout::Leaf(_) => false,
            Layout::Split {
                row,
                children,
                sizes,
            } => {
                if *row == dir.row()
                    && let Some(ix) = children.iter().position(|c| *c == Layout::Leaf(target))
                {
                    let half = sizes[ix] / 2.;
                    sizes[ix] = half;
                    let at = if dir.before() { ix } else { ix + 1 };
                    children.insert(at, Layout::Leaf(new));
                    sizes.insert(at, half);
                    return true;
                }
                children.iter_mut().any(|c| c.split(target, new, dir))
            }
        }
    }

    /// Takes `id` out. Returns `None` when nothing is left, so the tab can
    /// close; a split left with one child becomes that child, and the
    /// others share the space that freed up.
    pub fn remove(self, id: EntityId) -> Option<Layout> {
        match self {
            Layout::Leaf(leaf) if leaf == id => None,
            Layout::Leaf(_) => Some(self),
            Layout::Split {
                row,
                children,
                sizes,
            } => {
                let (mut children, sizes): (Vec<Layout>, Vec<f32>) = children
                    .into_iter()
                    .zip(sizes)
                    .filter_map(|(c, s)| c.remove(id).map(|c| (c, s)))
                    .unzip();
                match children.len() {
                    0 => None,
                    1 => children.pop(),
                    _ => {
                        let total: f32 = sizes.iter().sum();
                        let sizes = sizes.into_iter().map(|s| s / total).collect();
                        Some(Layout::Split {
                            row,
                            children,
                            sizes,
                        })
                    }
                }
            }
        }
    }

    /// The split at `path` (child indexes from the root), if there is one.
    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Layout> {
        match path.split_first() {
            None => Some(self),
            Some((ix, rest)) => match self {
                Layout::Split { children, .. } => children.get_mut(*ix)?.at_mut(rest),
                Layout::Leaf(_) => None,
            },
        }
    }

    /// Moves the divider after child `ix` of the split at `path` to
    /// `position` (0 to 1 across that split). Neither neighbour gets
    /// smaller than a tenth of the split.
    pub fn resize(&mut self, path: &[usize], ix: usize, position: f32) -> bool {
        let Some(Layout::Split { sizes, .. }) = self.at_mut(path) else {
            return false;
        };
        if ix + 1 >= sizes.len() {
            return false;
        }
        let start: f32 = sizes[..ix].iter().sum();
        let end = start + sizes[ix] + sizes[ix + 1];
        if end - start < MIN_SHARE * 2. {
            return false;
        }
        let at = position.clamp(start + MIN_SHARE, end - MIN_SHARE);
        let changed = (sizes[ix] - (at - start)).abs() > f32::EPSILON;
        sizes[ix] = at - start;
        sizes[ix + 1] = end - at;
        changed
    }

    /// Gives every child of the split at `path` the same share.
    pub fn equalize(&mut self, path: &[usize]) {
        if let Some(Layout::Split { sizes, .. }) = self.at_mut(path) {
            let n = sizes.len() as f32;
            sizes.iter_mut().for_each(|s| *s = 1. / n);
        }
    }
}

/// One title-bar tab: its sessions, the one in front, and how input goes.
pub struct Group {
    /// Stable across splits, for element ids.
    pub key: u64,
    pub layout: Layout,
    pub focused: EntityId,
    /// Typing in one session types in all of them.
    pub broadcast: bool,
    /// One session fills the tab, with the others listed beside it.
    pub maximized: bool,
    /// A name the user gave the tab, shown instead of "Workspace".
    pub name: Option<SharedString>,
    /// The session the tab began with; the window takes its colors while
    /// it is still in the tab, whichever pane has focus.
    pub owner: EntityId,
}

impl Group {
    pub fn new(key: u64, id: EntityId) -> Self {
        Self {
            key,
            layout: Layout::Leaf(id),
            focused: id,
            broadcast: false,
            maximized: false,
            name: None,
            owner: id,
        }
    }

    /// The session whose colors the window wears.
    pub fn lead(&self) -> EntityId {
        if self.layout.contains(self.owner) {
            self.owner
        } else {
            self.layout
                .leaves()
                .first()
                .copied()
                .unwrap_or(self.focused)
        }
    }

    pub fn len(&self) -> usize {
        self.layout.leaves().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> EntityId {
        EntityId::from(n)
    }

    fn sizes(l: &Layout) -> Vec<f32> {
        match l {
            Layout::Split { sizes, .. } => sizes.clone(),
            Layout::Leaf(_) => vec![],
        }
    }

    #[test]
    fn splits_nest_and_flatten() {
        let mut l = Layout::Leaf(id(1));
        assert!(l.split(id(1), id(2), Dir::Right));
        assert!(l.split(id(2), id(3), Dir::Right));
        assert_eq!(l.leaves(), vec![id(1), id(2), id(3)]);
        assert!(matches!(&l, Layout::Split { row: true, children, .. } if children.len() == 3));
        assert_eq!(sizes(&l), vec![0.5, 0.25, 0.25]);

        assert!(l.split(id(1), id(4), Dir::Up));
        assert_eq!(l.leaves(), vec![id(4), id(1), id(2), id(3)]);
        assert!(l.split(id(2), id(5), Dir::Left));
        assert_eq!(l.leaves(), vec![id(4), id(1), id(5), id(2), id(3)]);
        assert!(!l.split(id(9), id(6), Dir::Down));
    }

    #[test]
    fn removing_collapses_single_children() {
        let mut l = Layout::Leaf(id(1));
        l.split(id(1), id(2), Dir::Right);
        l.split(id(2), id(3), Dir::Down);
        let l = l.remove(id(3)).unwrap();
        assert_eq!(
            l,
            Layout::Split {
                row: true,
                children: vec![Layout::Leaf(id(1)), Layout::Leaf(id(2))],
                sizes: vec![0.5, 0.5],
            }
        );
        let l = l.remove(id(1)).unwrap();
        assert_eq!(l, Layout::Leaf(id(2)));
        assert_eq!(l.remove(id(2)), None);
    }

    #[test]
    fn dividers_move_within_limits() {
        let mut l = Layout::Leaf(id(1));
        l.split(id(1), id(2), Dir::Right);
        l.split(id(2), id(3), Dir::Right);
        assert!(l.resize(&[], 0, 0.3));
        assert_eq!(sizes(&l), vec![0.3, 0.45, 0.25]);
        // Clamped so the middle pane keeps a tenth.
        l.resize(&[], 0, 0.9);
        let s = sizes(&l);
        assert!((s[0] - 0.65).abs() < 1e-5 && (s[1] - 0.1).abs() < 1e-5);
        assert!(!l.resize(&[], 2, 0.5));
        assert!(!l.resize(&[7], 0, 0.5));

        // Removing a pane gives its share to the others.
        let l2 = l.clone().remove(id(3)).unwrap();
        let s = sizes(&l2);
        assert!((s.iter().sum::<f32>() - 1.).abs() < 1e-5);

        l.equalize(&[]);
        assert!(sizes(&l).iter().all(|s| (s - 1. / 3.).abs() < 1e-5));
    }
}
