//! Width constraint.
//!
//! Port of upstream `rich/constrain.py`. [`Constrain`] renders a child within a
//! reduced maximum width.

use crate::console::{Console, ConsoleOptions};
use crate::measure::Measurement;
use crate::protocol::Renderable;
use crate::segment::Segment;

/// Limits a child renderable to at most `width` cells. Mirrors `rich.constrain.Constrain`.
pub struct Constrain {
    child: Box<dyn Renderable>,
    width: Option<usize>,
}

impl std::fmt::Debug for Constrain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Constrain")
            .field("width", &self.width)
            .finish_non_exhaustive()
    }
}

impl Constrain {
    /// Constrain `child` to `width` cells (or leave unconstrained when `None`).
    pub fn new(child: Box<dyn Renderable>, width: Option<usize>) -> Self {
        Constrain { child, width }
    }
}

impl Renderable for Constrain {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let width = match self.width {
            Some(width) => width.min(options.max_width),
            None => options.max_width,
        };
        let child_options = options.update_width(width);
        // `console.render(self.renderable, child_options)`, which yields
        // nothing in no width.
        console.render(self.child.as_ref(), Some(&child_options))
    }

    /// Port of `Constrain.__rich_measure__`: the child measured within the
    /// constraint (`Measurement.get` then caps it at the outer width).
    fn measure(&self, console: &Console, options: &ConsoleOptions) -> Measurement {
        let options = match self.width {
            Some(width) => options.update_width(width),
            None => options.clone(),
        };
        Measurement::get(console, &options, self.child.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::r#box::SQUARE;
    use crate::color::ColorSystem;
    use crate::panel::Panel;
    use crate::text::Text;

    #[test]
    fn constrains_panel_width() {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(20)
            .build();
        let panel = Panel::new(Box::new(Text::new("hi"))).box_set(SQUARE);
        let constrained = Constrain::new(Box::new(panel), Some(10));
        let out = console.render_export(&constrained);
        assert_eq!(out, "┌────────┐\n│ hi     │\n└────────┘\n");
    }
}
