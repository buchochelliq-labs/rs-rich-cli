//! Source interpretation only; rectangular allocation uses the shared layout solver.
use super::*;
use crate::engine::Rect;
use crate::model::source::{RunLocation, RunPiece, SourcePosition, SourceRelations};
use rich_intuituive::Axis;
use rich_intuituive::Size;
use rich_intuituive::StackLayout;
use rich_intuituive::layout::{Track, adaptive_columns, split};
use rich_intuituive::screen::Rect as Cells;
use std::collections::HashSet;

pub(super) struct TextGroup {
    pub runs: Vec<Run>,
    pub owner: Option<usize>,
    pub rect: Option<Rect>,
}

fn block_of(location: &RunLocation) -> usize {
    match *location {
        RunLocation::Block { block, .. }
        | RunLocation::Cell { block, .. }
        | RunLocation::Caption { block } => block,
    }
}

// Borrowed, disposable indexes for one projection. The retained source graph and
// Page stay immutable; no text, pixels or replacement ownership graph is copied.
pub(super) struct Context<'a> {
    page: &'a Page,
    pub(super) relations: &'a SourceRelations,
    owners: Vec<Option<usize>>,
    pieces: Vec<Vec<&'a RunPiece>>,
    boundaries: Vec<Option<usize>>,
    node_by_id: HashMap<NodeId, usize>,
    alias_for: Vec<Option<usize>>,
    aliases: Vec<Option<Alias>>,
    owned_kinds: Vec<u8>,
}
struct Alias {
    shown: usize,
    rect: Rect,
    layers: HashSet<Option<usize>>,
}
impl<'a> Context<'a> {
    pub(super) fn new(source: &'a SourcePage, adapt: Adapt) -> Self {
        let rel = &source.relations;
        let page = source.page().as_ref();
        let mut owners = vec![None; page.blocks.len()];
        let mut pieces = vec![Vec::new(); page.blocks.len()];
        let mut owned_kinds = vec![0u8; rel.nodes.len()];
        for piece in &rel.blocks {
            owners[piece.block] = Some(piece.node);
            owned_kinds[piece.node] |= match page.blocks[piece.block].kind {
                BlockKind::Media(m) if page.media[m].kind == MediaKind::Video => 1,
                BlockKind::Log(_) => 2,
                _ => 0,
            };
        }
        for piece in &rel.runs {
            pieces[block_of(&piece.location)].push(piece);
        }
        let boundary_roots: HashSet<_> = rel
            .grids
            .iter()
            .filter(|_| adapt.on(Rule::SnapGrids))
            .flat_map(|g| g.items.iter().copied())
            .chain(
                rel.figures
                    .iter()
                    .filter(|_| adapt.on(Rule::FigureFlow))
                    .map(|f| f.node),
            )
            .collect();
        let mut aliases = Vec::new();
        let mut alias_roots = HashMap::new();
        if adapt.on(Rule::ScreenReaderTwins) {
            for &(spoken, shown) in &rel.twins {
                alias_roots.insert(spoken, aliases.len());
                aliases.push(rel.nodes[shown].rect.map(|rect| {
                    Alias {
                        shown,
                        rect,
                        // Known counterpart pieces must survive in this exact layer.
                        layers: rel
                            .runs
                            .iter()
                            .filter(|p| rel.contains(shown, p.node))
                            .map(|p| &page.blocks[block_of(&p.location)])
                            .filter(|b| !b.stack.covered)
                            .map(|b| b.stack.layer)
                            .collect(),
                    }
                }));
            }
        }
        let mut boundaries = vec![None; rel.nodes.len()];
        let mut alias_for = vec![None; rel.nodes.len()];
        for (i, node) in rel.nodes.iter().enumerate() {
            boundaries[i] = if boundary_roots.contains(&i) {
                Some(i)
            } else {
                node.parent.and_then(|p| boundaries[p])
            };
            alias_for[i] = node
                .parent
                .and_then(|p| alias_for[p])
                .or_else(|| alias_roots.get(&i).copied());
        }
        for (i, node) in rel.nodes.iter().enumerate().rev() {
            if let Some(parent) = node.parent {
                owned_kinds[parent] |= owned_kinds[i];
            }
        }
        Self {
            page,
            relations: rel,
            owners,
            pieces,
            boundaries,
            node_by_id: rel
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.node, i))
                .collect(),
            alias_for,
            aliases,
            owned_kinds,
        }
    }
    fn page(&self) -> &Page {
        self.page
    }
    pub(super) fn owner(&self, block: usize) -> Option<usize> {
        self.owners[block]
    }
    /// The source node a browser node is, if the source graph has it.
    pub(super) fn node_index(&self, node: NodeId) -> Option<usize> {
        self.node_by_id.get(&node).copied()
    }
    fn node_rect(&self, node: NodeId) -> Option<Rect> {
        self.relations.nodes[*self.node_by_id.get(&node)?].rect
    }
}
fn alias(source: &Context<'_>, node: usize, block: usize) -> Option<(usize, Rect)> {
    let alias = source.aliases[source.alias_for[node]?].as_ref()?;
    alias
        .layers
        .contains(&source.page.blocks[block].stack.layer)
        .then_some((alias.shown, alias.rect))
}
pub(super) fn has_alias(source: &Context<'_>, block: usize, marks: &Marks) -> bool {
    marks.adapt.on(Rule::ScreenReaderTwins)
        && source.pieces[block].iter().any(|p| {
            matches!(p.location, RunLocation::Block { .. })
                && alias(source, p.node, block).is_some()
        })
}

pub(super) fn text_groups(source: &Context<'_>, block: usize, marks: &Marks) -> Vec<TextGroup> {
    groups_at(
        source,
        block,
        &source.page().blocks[block].runs,
        marks,
        |run| RunLocation::Block { block, run },
    )
}

pub(super) fn cell_groups(
    source: &Context<'_>,
    block: usize,
    row: usize,
    cell: usize,
    runs: &[Run],
    marks: &Marks,
) -> Vec<TextGroup> {
    groups_at(source, block, runs, marks, |run| RunLocation::Cell {
        block,
        row,
        cell,
        run,
    })
}

/// How far after a text, in CSS pixels, its twin may start and still go
/// on in its line.
const ALONG: f64 = 16.0;

fn groups_at(
    source: &Context<'_>,
    block: usize,
    runs: &[Run],
    marks: &Marks,
    location: impl Fn(usize) -> RunLocation,
) -> Vec<TextGroup> {
    let rel = &source.relations;
    let owner = source.owner(block);
    let first = location(0);
    let pieces: Vec<_> = source.pieces[block]
        .iter()
        .copied()
        .filter(|p| match (&p.location, &first) {
            (RunLocation::Block { .. }, RunLocation::Block { .. }) => true,
            (
                RunLocation::Cell {
                    row: a, cell: b, ..
                },
                RunLocation::Cell {
                    row: c, cell: d, ..
                },
            ) => a == c && b == d,
            (RunLocation::Caption { .. }, RunLocation::Caption { .. }) => true,
            _ => false,
        })
        .collect();
    let mixed_alias = marks.adapt.on(Rule::ScreenReaderTwins)
        && pieces
            .iter()
            .any(|p| alias(source, p.node, block).is_some());
    let own_boundary = owner.and_then(|n| source.boundaries[n]);
    let mixed_owner = pieces
        .iter()
        .any(|p| source.boundaries[p.node] != own_boundary);
    // Pieces of a row of chips (tags, a nav's links, a facts row: items
    // no taller than a padded line) stay one text, wrapped in the block as
    // a line of words: in their own boxes, narrower in Chrome's font than
    // in cells, they ran into each other and stacked.
    let chips = pieces.iter().all(|p| {
        source.boundaries[p.node] == own_boundary
            || source.boundaries[p.node]
                .and_then(|b| rel.nodes[b].rect)
                .is_none_or(|r| r.height <= crate::model::CHIP_HEIGHT)
    });
    if !mixed_alias && (!mixed_owner || chips) {
        return vec![TextGroup {
            runs: runs.to_vec(),
            owner,
            rect: None,
        }];
    }
    let mut groups: Vec<TextGroup> = Vec::new();
    for (run_index, run) in runs.iter().enumerate() {
        let mut ranges: Vec<_> = pieces
            .iter()
            .copied()
            .filter(|p| p.location == location(run_index))
            .collect();
        ranges.sort_by_key(|p| p.bytes.start);
        let mut end = 0;
        for piece in ranges {
            if piece.bytes.start > end {
                let mut gap = run.clone();
                gap.text = run.text[end..piece.bytes.start].to_string();
                if let Some(last) = groups.last_mut() {
                    last.runs.push(gap);
                } else {
                    groups.push(TextGroup {
                        runs: vec![gap],
                        owner,
                        rect: None,
                    });
                }
            }
            let target = marks
                .adapt
                .on(Rule::ScreenReaderTwins)
                .then(|| alias(source, piece.node, block))
                .flatten();
            let (at, rect) = target.map_or(
                (
                    piece.node,
                    mixed_alias.then_some(rel.nodes[piece.node].rect).flatten(),
                ),
                |(n, r)| (n, Some(r)),
            );
            let mut fragment = run.clone();
            fragment.text = run.text[piece.bytes.clone()].to_string();
            let key = source.boundaries[at].unwrap_or(at);
            // Text split between a grid's items (links in a wrapping flex
            // row) stands where its own item's text is, not at the whole
            // block's place: there each piece started at the block's left,
            // and the pieces stacked one under another.
            let placed = !mixed_alias && rect.is_none() && source.boundaries[at].is_some();
            // It is as wide as its item, whose box holds it (a proportional
            // word can be wider in cells than in Chrome's pixels).
            let rect = if placed {
                let item = source.boundaries[at].and_then(|b| rel.nodes[b].rect);
                rel.nodes[piece.node].rect.map(|r| match item {
                    Some(b) => Rect::new(b.x, r.y, b.width, r.height),
                    None => r,
                })
            } else {
                rect
            };
            // A screen reader's twin that goes on the line of the text
            // before it, in the same control (a tab's count after its
            // label), goes on in that text: placed apart, each a little
            // wider in cells than in pixels, they fell a row each.
            let continues = |g: &TextGroup| {
                mixed_alias
                    && g.runs
                        .iter()
                        .rev()
                        .find(|r| !r.text.trim().is_empty())
                        .is_some_and(|r| r.control == fragment.control)
                    && match (g.rect, rect) {
                        (Some(a), Some(b)) => {
                            b.y < a.bottom()
                                && a.y < b.bottom()
                                && b.x >= a.x
                                && b.x <= a.right() + ALONG
                        }
                        _ => false,
                    }
            };
            let joins = groups.last().is_some_and(&continues);
            if joins
                && groups
                    .last()
                    .and_then(|g| {
                        // (The words it twins are not drawn beside it.)
                        g.runs
                            .iter()
                            .rev()
                            .find(|r| r.twin != Some(crate::model::Twin::Shown))
                    })
                    .is_some_and(|r| r.text.ends_with(char::is_whitespace))
            {
                fragment.text = fragment.text.trim_start().to_string();
            }
            if let Some(last) = groups.last_mut().filter(|g| {
                joins
                    || ((g.rect == rect || (placed && g.rect.is_some() && rect.is_some()))
                        && g.owner.map(|n| source.boundaries[n].unwrap_or(n)) == Some(key))
            }) {
                if let (true, Some(a), Some(b)) = (placed || mixed_alias, last.rect, rect) {
                    last.rect = Some(union_rect(a, b));
                }
                last.runs.push(fragment);
            } else {
                groups.push(TextGroup {
                    runs: vec![fragment],
                    owner: Some(at),
                    rect,
                });
            }
            end = piece.bytes.end;
        }
        if end < run.text.len() {
            let mut tail = run.clone();
            tail.text = run.text[end..].to_string();
            if let Some(last) = groups.last_mut() {
                last.runs.push(tail);
            } else {
                groups.push(TextGroup {
                    runs: vec![tail],
                    owner,
                    rect: None,
                });
            }
        }
    }
    groups
}

#[derive(Clone, Copy)]
struct Allocation {
    root: usize,
    original: Rect,
    target: Rect,
}
fn mapped(rect: Rect, a: Allocation) -> Rect {
    let scale = (a.target.width / a.original.width.max(1.0)).min(1.0);
    Rect::new(
        a.target.x + (rect.x - a.original.x).max(0.0) * scale,
        a.target.y + rect.y - a.original.y,
        rect.width * scale,
        rect.height,
    )
}
fn inherited(rel: &SourceRelations, allocations: &[Allocation], node: usize, rect: Rect) -> Rect {
    allocations
        .iter()
        .rev()
        .find(|a| rel.contains(a.root, node))
        .map_or(rect, |&a| mapped(rect, a))
}
/// Whether `node` is in a box taken out of the flow (`position:
/// absolute`, a code block's toolbar), itself or an ancestor.
pub(super) fn positioned(source: &Context<'_>, mut node: usize) -> bool {
    let rel = source.relations;
    loop {
        let n = &rel.nodes[node];
        if n.position == SourcePosition::Positioned && n.rect.is_some() {
            return true;
        }
        let Some(parent) = n.parent else {
            return false;
        };
        node = parent;
    }
}
fn ordinary_path(rel: &SourceRelations, root: usize, mut node: usize) -> bool {
    loop {
        let n = &rel.nodes[node];
        if n.position != SourcePosition::Flow && n.rect.is_some() {
            return false;
        }
        if node == root {
            return true;
        }
        let Some(parent) = n.parent else {
            return false;
        };
        node = parent;
    }
}
fn flow_context(rel: &SourceRelations, mut node: usize) -> bool {
    loop {
        let n = &rel.nodes[node];
        // The document layout object has bounds but no element style facts.
        let Some(parent) = n.parent else { return true };
        if n.rect.is_some() && n.position != SourcePosition::Flow {
            return false;
        }
        node = parent;
    }
}
fn containers(rel: &SourceRelations) -> Vec<usize> {
    let mut roots = Vec::new();
    for figure in &rel.figures {
        let mut parent = rel.nodes[figure.node].parent;
        while let Some(node) = parent {
            let n = &rel.nodes[node];
            if n.ordinary {
                if ordinary_path(rel, node, figure.node) && flow_context(rel, node) {
                    roots.push(node);
                }
                break;
            }
            // Only a boxless wrapper is transparent to ordinary flow.
            if n.rect.is_some() {
                break;
            }
            parent = n.parent;
        }
    }
    roots.sort_unstable();
    roots.dedup();
    let all = roots.clone();
    roots.retain(|&r| {
        !all.iter().any(|&other| {
            other != r && rel.contains(other, r) && grid_unit(rel, other, r).is_none()
        })
    });
    roots
}
// Outermost grid below this ordinary container: one independently allocated unit.
fn grid_unit(rel: &SourceRelations, root: usize, node: usize) -> Option<usize> {
    rel.grids
        .iter()
        .find(|g| g.node != root && rel.contains(root, g.node) && rel.contains(g.node, node))
        .map(|g| g.node)
}

fn members(rel: &SourceRelations, root: usize, items: &[Item]) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.source
                .is_some_and(|node| rel.contains(root, node) && ordinary_path(rel, root, node))
        })
        .map(|(i, _)| i)
        .collect()
}

pub(super) fn allocate(
    source: &Context<'_>,
    items: &mut [Item],
    columns: usize,
    cell: (f64, f64),
    marks: &Marks,
) -> Vec<(usize, f64, usize)> {
    let rel = &source.relations;
    let (cw, ch) = cell;
    let mut stacked = Vec::new();
    let mut allocations = Vec::<Allocation>::new();
    let flow_roots = if marks.adapt.on(Rule::FigureFlow) {
        containers(rel)
    } else {
        Vec::new()
    };
    if marks.adapt.on(Rule::SnapGrids) {
        for grid in &rel.grids {
            let Some(rect) = rel.nodes[grid.node].rect else {
                continue;
            };
            if rel.nodes[grid.node].position != SourcePosition::Flow
                || !flow_context(rel, grid.node)
            {
                continue;
            }
            let Some(boxes) = grid
                .items
                .iter()
                .map(|&i| rel.nodes[i].rect)
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let Some(first) = boxes.first() else { continue };
            // The established source-declared video/log pair keeps its wider minimum.
            // Membership is actual ancestry, including a log's atomic retained slot.
            let owns =
                |root: usize, video| source.owned_kinds[root] & if video { 1 } else { 2 } != 0;
            let paired = grid.items.len() == 2
                && ((owns(grid.items[0], true) && owns(grid.items[1], false))
                    || (owns(grid.items[1], true) && owns(grid.items[0], false)));
            // Unequal spans, overlap and unknown/positioned items are not equal cards.
            if boxes.len() < 2
                || first.width <= 0.0
                || first.height <= 0.0
                || grid
                    .items
                    .iter()
                    .any(|&n| !ordinary_path(rel, grid.node, n))
                || boxes.iter().enumerate().any(|(i, a)| {
                    boxes[..i].iter().any(|b| {
                        a.x < b.right() - 0.5
                            && b.x < a.right() - 0.5
                            && a.y < b.bottom() - 0.5
                            && b.y < a.bottom() - 0.5
                    })
                })
            {
                continue;
            }
            let count = boxes
                .iter()
                .map(|r| {
                    boxes
                        .iter()
                        .filter(|b| (b.y - r.y).abs() < ch / 2.0)
                        .count()
                })
                .max()
                .unwrap_or(1);
            if count < 2 {
                continue;
            }
            let mut target = inherited(rel, &allocations, grid.node, rect);
            if let Some(&root) = flow_roots
                .iter()
                .rev()
                .find(|&&root| grid_unit(rel, root, grid.node) == Some(grid.node))
                && let Some(parent) = rel.nodes[root].rect
            {
                let parent = inherited(rel, &allocations, root, parent);
                target.x = parent.x;
                target.width = parent.width;
            }
            let x0 = ((target.x / cw).round().max(0.0) as usize).min(columns - 1);
            let x1 = ((target.right() / cw).round().max(0.0) as usize).clamp(x0 + 1, columns);
            let widths_differ =
                !paired && boxes.iter().any(|r| (r.width - first.width).abs() > 1.0);
            let heights_differ =
                !paired && boxes.iter().any(|r| (r.height - first.height).abs() > 1.0);
            let (minimum, fits) = if paired {
                (32, 32)
            } else {
                (
                    crate::adapt::MIN_GRID_CELLS,
                    crate::adapt::FITTED_GRID_CELLS,
                )
            };
            // A row of short one-line pieces (a result's `23M` and
            // `11y ago`, chips) is not cards: snapped to card columns,
            // each would take a row of its own.
            // (A padded chip or pill is taller than its line, up to three
            // rows: what it holds is one line of text.)
            let one_line = |root: usize| {
                let held: Vec<_> = items
                    .iter()
                    .filter(|it| it.source.is_some_and(|n| rel.contains(root, n)))
                    .collect();
                // (A control's face is one row, however tall its box.)
                let face = |it: &Item| {
                    it.wrap
                        .as_ref()
                        .is_some_and(|(spans, _)| spans.iter().all(|s| s.control.is_some()))
                };
                held.first().is_some_and(|first| {
                    held.iter().all(|it| {
                        (it.bottom - it.top <= 1.5 * ch || face(it))
                            && (it.top - first.top).abs() < ch / 2.0
                    })
                })
            };
            let one_line = |r: &Rect, root: usize| r.height <= 3.0 * ch && one_line(root);
            let label = |r: &Rect, root: usize| r.height <= 1.5 * ch || one_line(r, root);
            if boxes
                .iter()
                .zip(&grid.items)
                .all(|(r, &root)| label(r, root) && r.width / cw < minimum as f64 / 2.0)
            {
                continue;
            }
            // A grid Chrome fitted stays as Chrome arranged it: the rule is
            // for columns too narrow to read in cells, never a second
            // opinion on a layout that works. Items of unequal widths are a
            // designed arrangement (a lead story's headline, picture and
            // side column): it keeps its columns unless one that holds
            // more than a label is under `fits` cells, and only then is
            // each item a vertical unit. Alike cards keep theirs when each
            // has `fits` cells, and otherwise flow into fewer columns.
            let in_room = target.width <= (x1 - x0) as f64 * cw + 1.0;
            // The cells an item has where the grid now is: an allocation
            // above it (a grid it is an item of) may have narrowed it.
            let scale = (target.width / rect.width.max(1.0)).min(1.0);
            let narrow = |r: &Rect| r.width * scale / cw < fits as f64;
            let fit = if widths_differ {
                if in_room
                    && !boxes
                        .iter()
                        .zip(&grid.items)
                        .any(|(r, &root)| narrow(r) && r.height > 2.0 * ch && !one_line(r, root))
                {
                    continue;
                }
                1
            } else {
                if !paired && in_room && !boxes.iter().any(narrow) {
                    continue;
                }
                adaptive_columns((x1 - x0) as u16, minimum as u16, 1, count)
            };
            // Fewer columns than Chrome's rows have: the grid gains rows, and
            // what follows it moves down by them once they are measured.
            // Cards of unequal heights are measured too: a row is as tall
            // as its tallest.
            if fit < count || (heights_differ && !widths_differ) {
                stacked.push((grid.node, target.bottom(), fit));
            }
            let tracks = vec![Track::new(Size::Flex(1)); fit];
            let cells = split(
                Cells::new(x0 as u16, 0, (x1 - x0) as u16, 1),
                Axis::Horizontal,
                &tracks,
                StackLayout::default().gap(1),
            );
            for (index, (&root, &original)) in grid.items.iter().zip(&boxes).enumerate() {
                let area = cells[index % fit];
                let target = Rect::new(
                    area.x as f64 * cw,
                    target.y + (index / fit) as f64 * first.height,
                    area.width as f64 * cw,
                    original.height,
                );
                allocations.push(Allocation {
                    root,
                    original,
                    target,
                });
            }
        }
        for item in items.iter_mut() {
            let Some(node) = item.source else { continue };
            let Some(&a) = allocations
                .iter()
                .rev()
                .find(|a| rel.contains(a.root, node) && ordinary_path(rel, a.root, node))
            else {
                // A positioned box in an item (a code block's sticky
                // toolbar) goes down with the item, where Chrome put it
                // in it: left behind, it stood among the next item's rows.
                // It moves across with it too, keeping its width (a
                // toolbar at the code's right edge stays at it): left at
                // its old columns when the item moved left (a sidebar
                // folded away), it stood at the screen's edge, away from
                // its code, and packed up beside the rows above.
                if let Some(a) = allocations
                    .iter()
                    .rev()
                    .find(|a| rel.contains(a.root, node))
                {
                    let dy = a.target.y - a.original.y;
                    item.top += dy;
                    item.bottom += dy;
                    if a.target.x != a.original.x || a.target.width < a.original.width {
                        let start = ((a.target.x / cw).round() as usize).min(columns - 1);
                        let end =
                            ((a.target.right() / cw).round() as usize).clamp(start + 1, columns);
                        let width = (item.source_x.1 - item.source_x.0).clamp(1, end - start);
                        // Its right edge's distance from the item's right
                        // edge, or its left edge's from the left, kept.
                        let from_right = a.original.right() - (item.source_x.1 as f64 * cw);
                        let from_left = item.source_x.0 as f64 * cw - a.original.x;
                        let x0 = if from_right < from_left {
                            ((a.target.right() - from_right.max(0.0)) / cw).round() as usize
                        } else {
                            ((a.target.x + from_left.max(0.0)) / cw).round() as usize + width
                        }
                        .saturating_sub(width)
                        .clamp(start, end - width);
                        item.x0 = x0;
                        item.x1 = x0 + width;
                    }
                }
                continue;
            };
            let rect = Rect::new(
                item.source_x.0 as f64 * cw,
                item.top,
                (item.source_x.1 - item.source_x.0) as f64 * cw,
                item.bottom - item.top,
            );
            let target = mapped(rect, a);
            let start = ((a.target.x / cw).round() as usize).min(columns - 1);
            let end = ((a.target.right() / cw).round() as usize).clamp(start + 1, columns);
            item.top = target.y;
            item.bottom = target.bottom();
            item.x0 = ((target.x / cw).round() as usize).clamp(start, end - 1);
            item.x1 = ((target.right() / cw).round() as usize).clamp(item.x0 + 1, end);
            item.allocation = Some((start, end));
        }
    }
    if marks.adapt.on(Rule::FigureFlow) {
        for root in flow_roots {
            let Some(rect) = rel.nodes[root].rect else {
                continue;
            };
            // The container's columns as the page has them, for its
            // members' indents.
            let (o0, o1) = (
                (rect.x / cw).round().max(0.0) as usize,
                (rect.right() / cw).round().max(0.0) as usize,
            );
            let rect = inherited(rel, &allocations, root, rect);
            let x0 = ((rect.x / cw).round().max(0.0) as usize).min(columns - 1);
            let x1 = ((rect.right() / cw).round().max(0.0) as usize).clamp(x0 + 1, columns);
            for i in members(rel, root, items) {
                let item = &mut items[i];
                if item
                    .source
                    .is_some_and(|node| grid_unit(rel, root, node).is_some())
                {
                    continue;
                }
                if let Some((table, _)) = item.row {
                    // A cell fragment may alias a different run root; its column
                    // allocation still belongs to the exact source table row.
                    let original = source.node_rect(table).unwrap_or(rect);
                    let scale = |x: usize| {
                        x0 + (((x as f64 * cw - original.x).max(0.0) / original.width.max(1.0))
                            * (x1 - x0) as f64)
                            .round() as usize
                    };
                    item.x0 = scale(item.source_x.0).clamp(x0, x1 - 1);
                    item.x1 = scale(item.source_x.1).clamp(item.x0 + 1, x1);
                    item.allocation = Some((item.x0, item.x1));
                } else {
                    // A text the page indents in its container (a block
                    // quote, a list's items) keeps its indent: it starts
                    // as many cells in, when the indent is a quarter of
                    // the container at most (not a box at its right, such
                    // as a floated figure's caption, which starts at the
                    // left).
                    let indent = item.source_x.0.saturating_sub(o0);
                    let width = o1.saturating_sub(o0);
                    // (Not a text that starts right of a float beside it:
                    // that is the float's room, and the text goes on
                    // under the float at the container's whole width.)
                    let beside_float = source.page.floats.iter().any(|f| {
                        !f.right
                            && f.rect.right() <= item.left + 1.0
                            && f.rect.x >= rect.x - 1.0
                            && f.rect.y < item.bottom
                            && item.top < f.rect.bottom()
                    });
                    let indented = item.wrap.is_some()
                        && item.media.is_none()
                        && !beside_float
                        && 4 * indent <= width;
                    let start = if indented {
                        (x0 + indent).min(x0 + (x1 - x0) / 4)
                    } else {
                        x0
                    };
                    item.x0 = start;
                    item.x1 = x1;
                    item.allocation = Some((start, x1));
                }
            }
        }
    }
    stacked
}

// After wrapping, measure each actual item subtree as one atomic unit, and
// stack the units in rows of the grid's snapped columns, each row as tall as
// its tallest unit. Nested grids have already been measured. Source anchors
// and actions never move.
pub(super) fn stack_grids(
    source: &Context<'_>,
    items: &mut [Item],
    roots: &[(usize, f64, usize)],
    columns: usize,
    cell: (f64, f64),
    stacking: Option<&Stacking>,
) {
    let rel = source.relations;
    for &(root, old_bottom, fit) in roots.iter().rev() {
        let grid = rel
            .grids
            .iter()
            .find(|g| g.node == root)
            .expect("allocated grid");
        let group = members(rel, root, items);
        if group.is_empty() {
            continue;
        }
        let top = group
            .iter()
            .map(|&i| items[i].top)
            .fold(f64::INFINITY, f64::min);
        let measured: Vec<_> = grid
            .items
            .iter()
            .map(|&unit| {
                let unit: Vec<_> = group
                    .iter()
                    .copied()
                    .filter(|&i| items[i].source.is_some_and(|n| rel.contains(unit, n)))
                    .collect();
                measure_grid(items, &unit, columns, cell.1, stacking.map(|s| (s, source)))
            })
            .collect();
        let fit = fit.max(1);
        let heights: Vec<usize> = measured
            .chunks(fit)
            .map(|row| row.iter().map(|(_, h)| *h).max().unwrap_or(0))
            .collect();
        let total: usize = heights.iter().sum();
        if total > u16::MAX as usize {
            continue;
        }
        let tracks: Vec<_> = heights
            .iter()
            .map(|h| Track::new(Size::Fixed(*h as u16)))
            .collect();
        let slots = split(
            Cells::new(0, 0, 1, total as u16),
            Axis::Vertical,
            &tracks,
            StackLayout::default(),
        );
        for (row, slot) in measured.chunks(fit).zip(slots) {
            for (unit, _) in row {
                for &(i, line) in unit {
                    items[i].top = top + (slot.y as usize + line) as f64 * cell.1;
                    items[i].bottom = items[i].top + items[i].lines.len() as f64 * cell.1;
                }
            }
        }
        let extra = (top + total as f64 * cell.1 - old_bottom).max(0.0);
        // Flow siblings after the expanded subtree must follow its full occupied
        // height. Ancestry/order identify them, not their source rectangles.
        let parent = roots
            .iter()
            .rev()
            .find(|(other, _, _)| *other != root && rel.contains(*other, root))
            .map(|(other, _, _)| *other);
        for item in items.iter_mut() {
            if item.source.is_some_and(|n| {
                n > root
                    && !rel.contains(root, n)
                    && flow_context(rel, n)
                    && parent.is_none_or(|parent| rel.contains(parent, n))
            }) {
                item.top += extra;
                item.bottom += extra;
            }
        }
    }
}

pub(super) fn stack_figures(
    source: &Context<'_>,
    items: &mut [Item],
    columns: usize,
    cell: (f64, f64),
    marks: &Marks,
) {
    if !marks.adapt.on(Rule::FigureFlow) {
        return;
    }
    let rel = &source.relations;
    for root in containers(rel).into_iter().rev() {
        let mut group = members(rel, root, items);
        if group.is_empty() {
            continue;
        }
        let old_bottom = group
            .iter()
            .map(|&i| items[i].bottom)
            .fold(f64::NEG_INFINITY, f64::max);
        group.sort_by_key(|&i| items[i].source);
        let top = group
            .iter()
            .map(|&i| items[i].top)
            .fold(f64::INFINITY, f64::min);
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Unit {
            Grid(usize),
            Row(NodeId, usize),
            Single(usize),
        }
        let mut units: Vec<(Unit, Vec<usize>)> = Vec::new();
        for i in group {
            let key =
                if let Some(grid) = items[i].source.and_then(|node| grid_unit(rel, root, node)) {
                    Unit::Grid(grid)
                } else if let Some((node, row)) = items[i].row {
                    Unit::Row(node, row)
                } else {
                    Unit::Single(i)
                };
            if let Some((_, unit)) = units.iter_mut().find(|(k, _)| *k == key) {
                unit.push(i);
            } else {
                units.push((key, vec![i]));
            }
        }
        // A short text Chrome set on the line of the box before it, just
        // after its words (a section heading's small "edit" link, a
        // smaller font, so its top is a few pixels lower), is on that
        // box's row, at its end: stacked as a unit of its own it stood
        // on a row of its own, above or under the heading.
        let (cw, ch) = cell;
        // (One line of a heading's larger font is up to two rows of
        // pixels tall.)
        let one_line = |items: &[Item], i: usize| {
            items[i].lines.len() == 1 && items[i].bottom - items[i].top <= 2.0 * ch
        };
        let words_of = |items: &[Item], i: usize| -> usize {
            items[i].lines[0]
                .spans
                .iter()
                .map(|s| super::cell_len(&s.text))
                .sum()
        };
        let mut k = 1;
        while k < units.len() {
            let (Unit::Single(b), Unit::Single(a)) = (units[k].0, units[k - 1].0) else {
                k += 1;
                continue;
            };
            // (In source order the short text can come first: the box at
            // the left is the line's start either way.)
            let (j, i) = if items[a].left <= items[b].left {
                (a, b)
            } else {
                (b, a)
            };
            let j_right = items[j].source_x.1 as f64 * cw;
            let level = one_line(items, i)
                && one_line(items, j)
                && items[i].run
                && items[i].media.is_none()
                && items[i].editor.is_none()
                && items[i].top < items[j].bottom
                && items[j].top < items[i].bottom
                && items[i].left >= j_right - cw
                && items[i].left - j_right <= super::LINE_GAP_CELLS as f64 * cw;
            if !level {
                k += 1;
                continue;
            }
            // The first keeps the cells its words need (at least its
            // box's), the second follows a cell after, as wide as before.
            let own = items[j].source_x.1.saturating_sub(items[j].source_x.0);
            let words = items[j].x1.min(items[j].x0 + words_of(items, j).max(own));
            let width = items[i]
                .x1
                .saturating_sub(items[i].x0)
                .min(words_of(items, i).max(1));
            let offset = items[i].source_x.0.saturating_sub(items[j].source_x.0);
            let x0 = (items[j].x0 + offset).max(words + 1);
            if x0 + width > items[j].x1.max(items[i].x1) {
                k += 1;
                continue;
            }
            items[j].x1 = words;
            items[i].x0 = x0;
            items[i].x1 = x0 + width;
            items[i].top = items[j].top;
            items[i].bottom = items[j].bottom;
            let (_, unit) = units.remove(k);
            units[k - 1].1.extend(unit);
            units[k - 1].1.sort_by_key(|&n| items[n].x0);
            units[k - 1].0 = Unit::Row(items[j].node, usize::MAX - j);
        }
        let measured: Vec<_> = units
            .iter()
            .map(|(key, unit)| {
                if matches!(key, Unit::Grid(_)) {
                    measure_grid(items, unit, columns, cell.1, None)
                } else {
                    (
                        unit.iter().map(|&i| (i, 0)).collect(),
                        unit.iter()
                            .map(|&i| items[i].lines.len())
                            .max()
                            .unwrap_or(0),
                    )
                }
            })
            .collect();
        // With `collapse-gaps`, the room Chrome left between units is
        // that rule's: a unit set apart from what ends above it (a
        // paragraph's margin, most of a row or more) starts a blank row
        // on. Stacked by their rows alone, an article's paragraphs and a
        // block quote ran together. (Without it, the stack has no gaps.)
        let apart = marks.adapt.on(Rule::CollapseGaps);
        let spans: Vec<(f64, f64)> = units
            .iter()
            .map(|(_, unit)| {
                unit.iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(t, b), &i| {
                        (t.min(items[i].top), b.max(items[i].bottom))
                    })
            })
            .collect();
        let gaps: Vec<usize> = spans
            .iter()
            .enumerate()
            .map(|(k, &(t, _))| {
                let edge = spans[..k]
                    .iter()
                    .map(|&(_, b)| b)
                    .filter(|&b| b <= t + 2.0)
                    .fold(f64::NEG_INFINITY, f64::max);
                usize::from(apart && edge.is_finite() && t - edge >= SET_APART * cell.1)
            })
            .collect();
        let heights: Vec<_> = measured
            .iter()
            .zip(&gaps)
            .map(|((_, h), gap)| *h + gap)
            .collect();
        let total: usize = heights.iter().sum();
        // Unrepresentably large groups keep their source placement.
        if total > u16::MAX as usize {
            continue;
        }
        let tracks: Vec<_> = heights
            .iter()
            .map(|&h| Track::new(Size::Fixed(h as u16)))
            .collect();
        let slots = split(
            Cells::new(0, 0, 1, total as u16),
            Axis::Vertical,
            &tracks,
            StackLayout::default(),
        );
        for (((unit, _), slot), gap) in measured.iter().zip(slots).zip(&gaps) {
            for &(i, row) in unit {
                items[i].top = top + (slot.y as usize + gap + row) as f64 * cell.1;
                items[i].bottom = items[i].top + items[i].lines.len() as f64 * cell.1;
            }
        }
        let extra = (top + total as f64 * cell.1 - old_bottom).max(0.0);
        // Preserve the enclosing flow's source order when this container grows.
        // A sibling's old source row cannot sort between newly wrapped members.
        let parent = rel
            .grids
            .iter()
            .rev()
            .flat_map(|g| &g.items)
            .find(|&&unit| rel.contains(unit, root))
            .copied();
        for item in items.iter_mut() {
            if item.source.is_some_and(|node| {
                node > root
                    && !rel.contains(root, node)
                    && flow_context(rel, node)
                    && parent.is_none_or(|parent| rel.contains(parent, node))
            }) {
                item.top += extra;
                item.bottom += extra;
            }
        }
    }
}

// Measure the existing grid's local rectangular placement after wrapping, without
// painting or changing its source membership, columns or internal offsets.
fn measure_grid(
    items: &[Item],
    unit: &[usize],
    columns: usize,
    ch: f64,
    stacking: Option<(&Stacking, &Context<'_>)>,
) -> (Vec<(usize, usize)>, usize) {
    let top = unit
        .iter()
        .map(|&i| items[i].top)
        .fold(f64::INFINITY, f64::min);
    let mut order = unit.to_vec();
    order.sort_by(|&a, &b| {
        items[a]
            .top
            .total_cmp(&items[b].top)
            .then(items[a].x0.cmp(&items[b].x0))
    });
    let mut skyline = vec![0usize; columns];
    let mut rows = HashMap::new();
    let mut placed = Vec::new();
    let mut ends = HashMap::new();
    // An item's columns, within the screen (a box widened for its longest
    // word may end past it).
    let span = |item: &Item| {
        let x1 = item.x1.min(columns);
        (item.x0.min(x1), x1)
    };
    for i in order {
        let item = &items[i];
        let (x0, x1) = span(item);
        let desired = ((item.top - top) / ch).round().max(0.0) as usize;
        let y = match item.row {
            Some(key) => *rows.entry(key).or_insert_with(|| {
                unit.iter()
                    .filter(|&&j| items[j].row == Some(key))
                    .flat_map(|&j| {
                        let (x0, x1) = span(&items[j]);
                        skyline[x0..x1].iter().copied()
                    })
                    .max()
                    .unwrap_or(0)
                    .max(desired)
            }),
            None => skyline[x0..x1]
                .iter()
                .copied()
                .max()
                .unwrap_or(0)
                .max(desired),
        };
        // Under what a block Chrome stacked above its own took (the next
        // comment under the last, its avatar too), as on the page.
        let y = match stacking {
            Some((stacking, source)) => {
                let floor = stacking.lowest_above(source, item.source, &ends);
                if floor.is_finite() {
                    y.max(floor as usize)
                } else {
                    y
                }
            }
            None => y,
        };
        for slot in &mut skyline[x0..x1] {
            *slot = y + item.lines.len();
        }
        if let Some((stacking, source)) = stacking {
            let anchor = item.anchor.unwrap_or(item.top);
            stacking.extend(
                source,
                item.source,
                anchor,
                (y + item.lines.len()) as f64,
                &mut ends,
            );
        }
        placed.push((i, y));
    }
    (placed, skyline.into_iter().max().unwrap_or(0))
}

/// The box holding both `a` and `b`.
fn union_rect(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

/// Block flow's order: a box starts under every box of an earlier sibling
/// that Chrome stacked above one of its ancestors (an answer's comments,
/// then the next answer, its vote column too). Moved by columns alone, a
/// narrow column beside a text that grew or a picture that gave its rows
/// back (a vote count beside comments) came up over the rows above it.
pub(super) struct Stacking {
    /// Each node's nearest earlier sibling stacked above it in the flow.
    prev: Vec<Option<usize>>,
    /// The page's floats, as source nodes: beside the flow, not in it.
    floats: HashSet<usize>,
}

/// How many earlier siblings are looked through for one stacked above.
const STACK_LOOKBACK: usize = 8;

impl Stacking {
    pub(super) fn new(source: &Context<'_>) -> Self {
        let rel = source.relations;
        let mut prev = vec![None; rel.nodes.len()];
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        // A float is beside the flow, not in its stack.
        let floats: HashSet<usize> = source
            .page
            .floats
            .iter()
            .filter_map(|f| source.node_index(f.node))
            .collect();
        for (i, node) in rel.nodes.iter().enumerate() {
            let (Some(parent), Some(rect)) = (node.parent, node.rect) else {
                continue;
            };
            if floats.contains(&i) {
                continue;
            }
            let siblings = children.entry(parent).or_default();
            if node.position == SourcePosition::Flow {
                prev[i] = siblings
                    .iter()
                    .rev()
                    .take(STACK_LOOKBACK)
                    .copied()
                    .find(|&s| {
                        let Some(r) = rel.nodes[s].rect else {
                            return false;
                        };
                        rel.nodes[s].position == SourcePosition::Flow
                            && r.height > 0.0
                            && r.bottom() <= rect.y + 1.0
                            && r.x < rect.right() - 1.0
                            && rect.x < r.right() - 1.0
                    });
            }
            siblings.push(i);
        }
        Self { prev, floats }
    }
}

/// Before the boxes are placed: block flow's order kept in pixels. Rows
/// given back above (a picture that loaded empty, a box that shrank) move
/// what is under them up by columns, and a grid stacked again moves what
/// follows it in its own container down: an answer's vote column, beside
/// the last answer's comments rather than under them, came up over them
/// while the comments went down. Every box of a block then starts no
/// higher than the lowest box of an earlier sibling Chrome stacked above
/// it; the block moves whole.
pub(super) fn keep_flow_order(source: &Context<'_>, stacking: &Stacking, items: &mut [Item]) {
    let rel = source.relations;
    // The boxes each node moves (those in its flow, and a positioned box
    // or a float in its box, a code block's toolbar; not one hung out of
    // it, a menu), and those in its flow that start in its box, its extent.
    let mut inside: Vec<Vec<usize>> = vec![Vec::new(); rel.nodes.len()];
    let mut extent: Vec<Vec<usize>> = vec![Vec::new(); rel.nodes.len()];
    for (i, item) in items.iter().enumerate() {
        let anchor = item.anchor.unwrap_or(item.top);
        let mut at = item.source;
        let mut flow = true;
        while let Some(c) = at {
            let within = rel.nodes[c]
                .rect
                .is_some_and(|r| anchor >= r.y - 1.0 && anchor < r.bottom() + 1.0);
            if flow || within {
                inside[c].push(i);
            }
            if flow && within {
                extent[c].push(i);
            }
            // (Nor a float's, past the float: it hangs beside what follows
            // its block, out of the block's extent, though it moves with it.)
            flow &= (rel.nodes[c].rect.is_none() || rel.nodes[c].position == SourcePosition::Flow)
                && !stacking.floats.contains(&c);
            at = rel.nodes[c].parent;
        }
    }
    for c in 0..rel.nodes.len() {
        if inside[c].is_empty() {
            continue;
        }
        if rel.nodes[c].rect.is_none() {
            continue;
        }
        let mut sibling = stacking.prev[c];
        let mut above = None;
        for _ in 0..STACK_LOOKBACK {
            let Some(s) = sibling else { break };
            if !extent[s].is_empty() {
                above = Some(s);
                break;
            }
            sibling = stacking.prev[s];
        }
        let Some(s) = above else { continue };
        let floor = extent[s]
            .iter()
            .map(|&i| items[i].bottom)
            .fold(f64::NEG_INFINITY, f64::max);
        let top = extent[c]
            .iter()
            .map(|&i| items[i].top)
            .fold(f64::INFINITY, f64::min);
        if !top.is_finite() {
            continue;
        }
        let by = floor - top;
        if by > 0.5 {
            for &i in &inside[c] {
                items[i].top += by;
                items[i].bottom += by;
            }
        }
    }
}

impl Stacking {
    /// Counts a box shown from `node`, which Chrome started at `anchor`,
    /// as ending at `end` for the nodes whose box it starts in.
    pub(super) fn extend(
        &self,
        source: &Context<'_>,
        node: Option<usize>,
        anchor: f64,
        end: f64,
        ends: &mut HashMap<usize, f64>,
    ) {
        let rel = source.relations;
        let mut at = node;
        while let Some(c) = at {
            if let Some(r) = rel.nodes[c].rect
                && anchor >= r.y - 1.0
                && anchor < r.bottom() + 1.0
            {
                let slot = ends.entry(c).or_insert(f64::NEG_INFINITY);
                *slot = slot.max(end);
            }
            // A float's boxes end the float, not the blocks it is in: what
            // follows them runs beside it.
            if self.floats.contains(&c) {
                break;
            }
            at = rel.nodes[c].parent;
        }
    }

    /// The lowest end counted in `ends` of the blocks Chrome stacked above
    /// one of `node`'s.
    pub(super) fn lowest_above(
        &self,
        source: &Context<'_>,
        node: Option<usize>,
        ends: &HashMap<usize, f64>,
    ) -> f64 {
        let rel = source.relations;
        let mut lowest = f64::NEG_INFINITY;
        let mut at = node;
        while let Some(c) = at {
            let mut sibling = self.prev[c];
            for _ in 0..STACK_LOOKBACK {
                let Some(s) = sibling else { break };
                if let Some(&end) = ends.get(&s) {
                    lowest = lowest.max(end);
                    break;
                }
                sibling = self.prev[s];
            }
            at = rel.nodes[c].parent;
        }
        lowest
    }
}
