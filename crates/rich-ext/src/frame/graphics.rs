use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use rich::Segment;

use super::{Change, Frame};

/// Something a terminal graphics protocol draws on a frame's cells.
///
/// This trait is open: it is meant to be implemented outside rs-rich-ext, by
/// users and plugins. A method added to it later has a default body, so an
/// implementation keeps compiling.
pub trait Graphic: Send + Sync + fmt::Debug {
    /// What is drawn: two graphics with one key draw the same pixels.
    fn key(&self) -> u64;

    /// The escape that draws animation frame `frame` with the cursor on the
    /// placement's top-left cell. It must leave the cursor where it found it
    /// (save and restore it around anything that moves it).
    fn draw(&self, frame: usize) -> String;

    /// Whether already presented in-cell data can be reused on movement.
    /// Sources sharing a terminal resource between incompatible rasters may
    /// disable this for those graphics. Both sides of a transition must allow it.
    fn can_reuse_data(&self) -> bool {
        true
    }

    /// Whether, drawn over its cells (an overlay), it hides every pixel of
    /// them: no transparency, no margin. Then a cell under it that the cell
    /// diff did not write is not repainted for an overlay that went away
    /// while this one is drawn over it, and a painter need not write the
    /// cells under it at all while it stays drawn there.
    fn opaque(&self) -> bool {
        false
    }

    /// Whether the image lives in the cells themselves (Kitty's Unicode
    /// placeholders): repainting the cells repaints it, and [`draw`](Self::draw)
    /// only makes sure the terminal holds the image.
    fn in_cells(&self) -> bool {
        false
    }
}

/// A graphic placed on a frame: its top-left cell, its size in cells, and
/// the animation frame that shows.
#[derive(Clone, Debug)]
pub struct Placement {
    /// The top row.
    pub row: usize,
    /// The left column.
    pub column: usize,
    /// The width in cells.
    pub cols: usize,
    /// The height in cells.
    pub rows: usize,
    /// What is drawn.
    pub graphic: Arc<dyn Graphic>,
    /// The animation frame shown (0 for a still graphic).
    pub frame: usize,
}

impl Placement {
    /// Whether `self` and `other` show the same thing in the same place.
    pub fn same(&self, other: &Placement) -> bool {
        self.row == other.row
            && self.column == other.column
            && self.cols == other.cols
            && self.rows == other.rows
            && self.frame == other.frame
            && self.graphic.key() == other.graphic.key()
    }

    /// The columns it covers.
    pub fn columns(&self) -> Range<usize> {
        self.column..self.column + self.cols
    }

    /// Whether `change` repainted any of its cells.
    pub fn touched_by(&self, change: &Change) -> bool {
        (self.row..self.row + self.rows).contains(&change.row)
            && change.columns.start < self.column + self.cols
            && self.column < change.columns.end
    }
}

/// Finds the graphics placed on a frame, and speaks for them to painters.
///
/// The graphics side channel: images placed on a frame's cells.
///
/// A [`Frame`] holds text; control segments are dropped. Terminal graphics
/// (Kitty, iTerm2 and Sixel images) travel beside the cells instead, as
/// [`Placement`]s: a row, a column, a size in cells, the [`Graphic`] and
/// which of its frames shows. Whatever paints the frame writes the cell
/// diff first, then works out from [`plan`] what graphics to redraw:
///
/// - an overlay (iTerm2, Sixel) is redrawn when it is new, moved, on another
///   animation frame, or when a cell under it was repainted (which wiped
///   it);
/// - an overlay that went away has its cells repainted, which wipes it;
/// - a graphic that lives in its cells (Kitty's Unicode placeholders) goes
///   and comes with those cells, so it is only ever *drawn* to make sure the
///   terminal holds the image.
///
/// The cells under a placement carry the layout (a micro asset's
/// placeholder cells), so the cell diff stays exact whatever the graphics
/// do, and a painter without graphics shows those cells and nothing leaks.
///
/// A [`PlacementSource`] finds the placements in a frame's cells (for micro
/// assets, the cells tagged `rich.micro`), may swap cells for others of the
/// same width before the frame is built ([`PlacementSource::prepare`]), and
/// releases what the terminal holds when the view closes.
///
/// This trait is open: it is meant to be implemented outside rs-rich-ext, by
/// users and plugins. A method added to it later has a default body, so an
/// implementation keeps compiling.
pub trait PlacementSource: Send + Sync {
    /// Swap cells of one painted line for others of the same width before
    /// the frame is built (for example, a micro asset's fallback cells for
    /// Kitty placeholder cells). The default keeps the line.
    fn prepare(&self, line: Vec<Segment>) -> Vec<Segment> {
        line
    }

    /// The placements on `frame`'s cells.
    fn placements(&self, frame: &Frame) -> Vec<Placement>;

    /// Placements using measured physical cell dimensions, if known. Existing
    /// sources may ignore these metrics and implement only `placements`.
    fn placements_with_metrics(
        &self,
        frame: &Frame,
        cell_pixels: Option<(u16, u16)>,
    ) -> Vec<Placement> {
        let _ = cell_pixels;
        self.placements(frame)
    }

    /// Placements on an already composed screen, with measured cell dimensions.
    /// The default preserves the Frame adapter used by existing painters.
    /// Sources may override this to borrow surviving cells and styles directly.
    fn placements_from_screen(
        &self,
        screen: &crate::surface::Screen,
        cell_pixels: Option<(u16, u16)>,
    ) -> Vec<Placement> {
        let mut segments = Vec::new();
        for line in screen.lines() {
            segments.extend(line);
            segments.push(Segment::line());
        }
        let frame = Frame::from_segments(&segments);
        self.placements_with_metrics(&frame, cell_pixels)
    }

    /// How long until an animation among the placements shows another frame,
    /// so an event loop knows when to repaint. `None` when nothing moves.
    fn next_change(&self) -> Option<Duration> {
        None
    }

    /// Release retired per-frame resources after planning the current placements.
    /// Append these commands to the same ordered output as that frame. Legacy
    /// sources need no per-frame cleanup and keep the default no-op behavior.
    fn reconcile(&self, retained: &[Placement]) -> String {
        let _ = retained;
        String::new()
    }

    /// Confirm successful writing of all output returned before this call.
    /// Sources may now release ID reservations for emitted deletions. A failed
    /// or merely queued write must not call this; manual painters own this step.
    fn output_written(&self) {}

    /// The escape that releases what the terminal holds for graphics this
    /// source placed, once the view closes, except those in `retained` (still
    /// on screen). Kitty images are deleted by id here.
    fn release(&self, retained: &[Placement]) -> String {
        let _ = retained;
        String::new()
    }
}

/// What a painter writes for graphics after the cell diff.
#[derive(Clone, Debug, Default)]
pub struct GraphicsPlan {
    /// Cells to repaint because the overlay drawn on them went away:
    /// `(row, columns)`.
    pub repaint: Vec<(usize, Range<usize>)>,
    /// Placements to draw, in order.
    pub draw: Vec<Placement>,
}

impl GraphicsPlan {
    /// Whether the plan draws or deletes nothing.
    pub fn is_empty(&self) -> bool {
        self.repaint.is_empty() && self.draw.is_empty()
    }
}

/// What to redraw going from `previous` placements to `next`, after the
/// cell `changes` were painted.
pub fn plan(previous: &[Placement], next: &[Placement], changes: &[Change]) -> GraphicsPlan {
    let mut out = GraphicsPlan::default();
    for old in previous {
        if old.graphic.in_cells() || next.iter().any(|new| new.same(old)) {
            continue;
        }
        // Repaint what the cell diff did not already.
        for row in old.row..old.row + old.rows {
            let mut open = None;
            for column in old.columns() {
                let painted = changes
                    .iter()
                    .any(|change| change.row == row && change.columns.contains(&column));
                match (painted, open) {
                    (false, None) => open = Some(column),
                    (true, Some(start)) => {
                        out.repaint.push((row, start..column));
                        open = None;
                    }
                    _ => {}
                }
            }
            if let Some(start) = open {
                out.repaint.push((row, start..old.column + old.cols));
            }
        }
    }
    for new in next {
        // In-cell graphics move with their cells; only the retained data matters.
        // Limit this proof to the previous successfully presented frame (or an
        // upload already scheduled here), never a persistent seen-id cache.
        let kept = if new.graphic.in_cells() {
            previous.iter().chain(out.draw.iter()).any(|old| {
                new.graphic.can_reuse_data()
                    && old.graphic.can_reuse_data()
                    && old.graphic.in_cells()
                    && old.graphic.key() == new.graphic.key()
                    && old.frame == new.frame
            })
        } else {
            previous.iter().any(|old| old.same(new))
        };
        let wiped = !new.graphic.in_cells()
            && (changes.iter().any(|change| new.touched_by(change))
                || out.repaint.iter().any(|(row, columns)| {
                    (new.row..new.row + new.rows).contains(row)
                        && columns.start < new.column + new.cols
                        && new.column < columns.end
                }));
        // Earlier overlays are painted first. If one intersects this
        // retained overlay, restore it on top in the source's order.
        let covered = !new.graphic.in_cells()
            && out.draw.iter().any(|lower| {
                !lower.graphic.in_cells()
                    && lower.row < new.row + new.rows
                    && new.row < lower.row + lower.rows
                    && lower.column < new.column + new.cols
                    && new.column < lower.column + lower.cols
            });
        if !kept || wiped || covered {
            out.draw.push(new.clone());
        }
    }
    // What an opaque overlay drawn this time covers needs no repaint first.
    let hides = |row: usize, column: usize| {
        out.draw.iter().any(|p| {
            !p.graphic.in_cells()
                && p.graphic.opaque()
                && (p.row..p.row + p.rows).contains(&row)
                && p.columns().contains(&column)
        })
    };
    if out.draw.iter().any(|p| p.graphic.opaque()) {
        let mut repaint = Vec::new();
        for (row, columns) in out.repaint.drain(..) {
            let mut open = None;
            for column in columns.clone() {
                match (hides(row, column), open) {
                    (false, None) => open = Some(column),
                    (true, Some(start)) => {
                        repaint.push((row, start..column));
                        open = None;
                    }
                    _ => {}
                }
            }
            if let Some(start) = open {
                repaint.push((row, start..columns.end));
            }
        }
        out.repaint = repaint;
    }
    out
}

impl Frame {
    /// This frame with `placements` beside its cells.
    pub fn with_placements(mut self, placements: Vec<Placement>) -> Frame {
        self.placements = placements;
        self
    }

    /// Replace the placements beside this frame's cells.
    pub fn set_placements(&mut self, placements: Vec<Placement>) {
        self.placements = placements;
    }

    /// The graphics placed on this frame's cells.
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_default_preserves_frame_rows_styles_and_metrics() {
        use crate::surface::Screen;
        use std::sync::Mutex;
        type ObservedFrame = (String, Vec<usize>, Option<(u16, u16)>);
        struct Legacy(Mutex<Vec<ObservedFrame>>);
        impl PlacementSource for Legacy {
            fn placements(&self, frame: &Frame) -> Vec<Placement> {
                self.placements_with_metrics(frame, None)
            }
            fn placements_with_metrics(
                &self,
                frame: &Frame,
                metrics: Option<(u16, u16)>,
            ) -> Vec<Placement> {
                assert!(frame.styles().get(frame.row(0)[0].style()).unwrap().bold() == Some(true));
                self.0.lock().unwrap().push((
                    frame.plain(),
                    (0..frame.height()).map(|r| frame.row_width(r)).collect(),
                    metrics,
                ));
                vec![at(0, 1, 7, 0)]
            }
        }
        let source = Legacy(Mutex::new(Vec::new()));
        let mut screen = Screen::new(5, 2);
        screen.write_lines(
            screen.area(),
            &[vec![Segment::new(
                "漢x",
                Some(rich::Style::parse("bold").unwrap()),
            )]],
        );
        let placements = source.placements_from_screen(&screen, Some((9, 18)));
        assert!(placements[0].same(&at(0, 1, 7, 0)));
        assert_eq!(
            *source.0.lock().unwrap(),
            [("漢x  \n     \n".into(), vec![5, 5], Some((9, 18)))]
        );
    }

    #[derive(Debug)]
    struct Image(u64, bool);

    impl Graphic for Image {
        fn key(&self) -> u64 {
            self.0
        }
        fn draw(&self, frame: usize) -> String {
            format!("<img{}:{frame}>", self.0)
        }
        fn in_cells(&self) -> bool {
            self.1
        }
    }

    fn at(row: usize, column: usize, key: u64, frame: usize) -> Placement {
        Placement {
            row,
            column,
            cols: 2,
            rows: 1,
            graphic: Arc::new(Image(key, false)),
            frame,
        }
    }

    fn change(row: usize, columns: Range<usize>) -> Change {
        Change { row, columns }
    }

    #[test]
    fn newly_drawn_lower_overlay_restores_retained_higher_overlay() {
        let high = at(0, 1, 2, 0);
        let lower = at(0, 0, 1, 0);
        let out = plan(std::slice::from_ref(&high), &[lower, high.clone()], &[]);
        assert_eq!(
            out.draw.iter().map(|p| p.graphic.key()).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn unchanged_placements_draw_nothing() {
        let placed = [at(0, 4, 1, 0)];
        assert!(plan(&placed, &placed, &[]).is_empty());
        // A change elsewhere leaves it.
        assert!(plan(&placed, &placed, &[change(0, 0..2)]).is_empty());
    }

    #[test]
    fn new_moved_animated_and_wiped_placements_are_drawn() {
        let old = [at(0, 4, 1, 0)];
        assert_eq!(plan(&[], &old, &[]).draw.len(), 1);
        let moved = plan(&old, &[at(0, 6, 1, 0)], &[]);
        assert_eq!(moved.draw.len(), 1);
        // Its old cells 4..6 are repainted; 6..8 are where it is now.
        assert_eq!(moved.repaint, vec![(0, 4..6)]);
        assert_eq!(plan(&old, &[at(0, 4, 1, 1)], &[]).draw.len(), 1);
        let wiped = plan(&old, &old, &[change(0, 5..9)]);
        assert_eq!(wiped.draw.len(), 1);
        assert!(wiped.repaint.is_empty());
    }

    #[derive(Debug)]
    struct Opaque(u64);

    impl Graphic for Opaque {
        fn key(&self) -> u64 {
            self.0
        }
        fn draw(&self, _frame: usize) -> String {
            String::new()
        }
        fn opaque(&self) -> bool {
            true
        }
    }

    #[test]
    fn an_opaque_overlay_drawn_over_old_cells_spares_their_repaint() {
        let opaque = |column, key| Placement {
            graphic: Arc::new(Opaque(key)),
            ..at(0, column, key, 0)
        };
        // A new frame in place: nothing to repaint under it.
        let out = plan(&[opaque(4, 1)], &[opaque(4, 2)], &[]);
        assert!(out.repaint.is_empty(), "{:?}", out.repaint);
        assert_eq!(out.draw.len(), 1);
        // Moved one cell: only the cell it left.
        let out = plan(&[opaque(4, 1)], &[opaque(5, 1)], &[]);
        assert_eq!(out.repaint, vec![(0, 4..5)]);
        // An overlay that is not opaque keeps the whole repaint.
        let out = plan(&[at(0, 4, 1, 0)], &[at(0, 4, 2, 0)], &[]);
        assert_eq!(out.repaint, vec![(0, 4..6)]);
    }

    #[test]
    fn a_removed_overlay_repaints_only_cells_the_diff_did_not() {
        let old = [at(1, 4, 1, 0)];
        let out = plan(&old, &[], &[change(1, 3..5)]);
        assert_eq!(out.repaint, vec![(1, 5..6)]);
        assert!(out.draw.is_empty());
    }

    #[test]
    fn in_cell_data_survives_movement_fragments_but_not_absence_or_frame_change() {
        let old = Placement {
            graphic: Arc::new(Image(9, true)),
            ..at(0, 0, 9, 0)
        };
        let moved = Placement {
            row: 2,
            column: 3,
            cols: 1,
            rows: 3,
            ..old.clone()
        };
        assert!(!old.same(&moved));
        assert!(
            plan(
                std::slice::from_ref(&old),
                &[moved.clone(), old.clone()],
                &[change(0, 0..8)]
            )
            .is_empty()
        );
        let initial = plan(&[], &[moved.clone(), old.clone(), at(4, 0, 3, 0)], &[]);
        assert_eq!(initial.draw.len(), 2);
        assert_eq!(initial.draw[0].graphic.key(), 9);
        assert_eq!(initial.draw[1].graphic.key(), 3);
        assert_eq!(plan(&[], std::slice::from_ref(&moved), &[]).draw.len(), 1);
        assert_eq!(
            plan(
                std::slice::from_ref(&old),
                &[Placement {
                    frame: 1,
                    ..moved.clone()
                }],
                &[]
            )
            .draw
            .len(),
            1
        );
        assert_eq!(
            plan(
                &[old],
                &[Placement {
                    graphic: Arc::new(Image(10, true)),
                    ..moved
                }],
                &[]
            )
            .draw
            .len(),
            1
        );
    }

    #[test]
    fn graphics_in_cells_are_drawn_once_and_never_repainted() {
        let kitty = Placement {
            graphic: Arc::new(Image(9, true)),
            ..at(0, 0, 9, 0)
        };
        assert_eq!(plan(&[], std::slice::from_ref(&kitty), &[]).draw.len(), 1);
        let again = plan(
            std::slice::from_ref(&kitty),
            std::slice::from_ref(&kitty),
            &[change(0, 0..2)],
        );
        assert!(again.is_empty());
        assert!(plan(std::slice::from_ref(&kitty), &[], &[]).is_empty());
    }
}
