//! `#[derive(RichRecord)]` option errors, all reported at once (#951 items 9, 10).
#[derive(rich_ext::RichRecord)]
#[rich(colour = "red", panel, table)]
struct Options {
    #[rich(justify = up)]
    a: u8,
    #[rich(display, format = "{:.1}")]
    b: f64,
    #[rich(justify = "middle")]
    c: u8,
}

fn main() {}
