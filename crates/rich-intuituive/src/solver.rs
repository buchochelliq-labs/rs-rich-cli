//! How a stack shares its length: [`Solver`]. intuiTUIve's own, and,
//! behind the off-by-default `ratatui-layout` feature, ratatui's.
//!
//! intuiTUIve's own solver takes percentages of the room the gaps leave,
//! rounded down, and gives flexible children what is left. Ratatui's
//! `Layout` takes them of the whole length and lets a constraint solver
//! (kasuari, ratatui's fork of cassowary) squeeze what does not fit, so a
//! row ported from ratatui puts its cells 1–3 columns off with the native
//! solver. This module sets up the same constraints, at the same strengths,
//! as ratatui-core's `Layout::split` (MIT), and rounds the answer as it
//! does, so the cells land where ratatui puts them. That promise follows
//! ratatui's behaviour, not ours: the solver reproduces ratatui-core 0.30,
//! and a change in ratatui's layout is followed in a minor release.

#[cfg(feature = "ratatui-layout")]
mod ratatui;

use crate::layout::{Justify, Track};

/// How a [`column`](crate::column) or [`row`](crate::row) shares its
/// length among its children: [`Node::solver`](crate::Node::solver).
/// [`Ratatui`](Self::Ratatui) and [`RatatuiLegacy`](Self::RatatuiLegacy)
/// are there with the `ratatui-layout` feature only (kasuari, ratatui's
/// constraint solver, is its dependency).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Solver {
    /// intuiTUIve's own (the default): percentages and ratios of the length
    /// the gaps leave, rounded down; flexible children share what is left,
    /// the last taking the remainder; too much is taken back from the end.
    #[default]
    Native,
    /// Ratatui's `Layout` with the stack's [`Justify`] as its `Flex`
    /// (`Start` by default: a ratatui `Table`'s columns). Percentages and
    /// ratios are of the whole length, gaps are its `spacing`, and what
    /// does not fit is squeezed as ratatui's solver squeezes it.
    /// [`Size::Fixed`] is `Length`, [`Size::Percent`] `Percentage`,
    /// [`Size::Ratio`] `Ratio`, [`Size::Flex`] `Fill`, [`Size::Auto`] a
    /// `Length` of the content; a minimum or maximum is a `Min` or `Max`
    /// over it. Not for wrapping stacks, which keep the native solver.
    /// Where the answer is not unique (fixed lengths against equal spacers,
    /// or that do not fit), which one the solver finds follows a hash order
    /// that changes from run to run, as ratatui's does: the cells can then
    /// land a column apart between runs.
    ///
    /// It reproduces ratatui-core 0.30's `Layout::split`; a change in
    /// ratatui's layout is followed in a minor release.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::Solver;
    ///
    /// let cells = || [label("a").percent(50), label("b").percent(50)];
    /// // Native: half each of the 19 cells the gap leaves.
    /// let native = App::new(move || row(cells()).gap(1));
    /// let mut driver = native.driver(20, 1);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0], "a         b         ");
    /// // Ratatui: half each of the 20, the second squeezed by the gap.
    /// let ratatui = App::new(move || row(cells()).gap(1).solver(Solver::Ratatui));
    /// let mut driver = ratatui.driver(20, 1);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0], "a          b        ");
    /// ```
    #[cfg(feature = "ratatui-layout")]
    #[cfg_attr(docsrs, doc(cfg(feature = "ratatui-layout")))]
    Ratatui,
    /// [`Ratatui`](Self::Ratatui) with `Flex::Legacy`, ratatui's default
    /// for a `Layout`: the last child takes what is left over.
    #[cfg(feature = "ratatui-layout")]
    #[cfg_attr(docsrs, doc(cfg(feature = "ratatui-layout")))]
    RatatuiLegacy,
}

/// Each track's offset and length when `solver` is ratatui's, or `None`
/// for the native solver, which the caller runs itself.
#[cfg_attr(not(feature = "ratatui-layout"), allow(unused_variables))]
pub(crate) fn placed(
    start: u16,
    total: u16,
    gap: u16,
    tracks: &[Track],
    solver: Solver,
    justify: Justify,
) -> Option<Vec<(u16, u16)>> {
    match solver {
        Solver::Native => None,
        #[cfg(feature = "ratatui-layout")]
        _ => Some(ratatui::split(start, total, gap, tracks, solver, justify)),
    }
}
