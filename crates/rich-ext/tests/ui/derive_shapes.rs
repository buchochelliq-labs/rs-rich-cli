//! Shapes `#[derive(RichRecord)]` refuses (#951 item 9).
#[derive(rich_ext::RichRecord)]
enum Never {}

#[derive(rich_ext::RichRecord)]
union Bits {
    int: u32,
    float: f32,
}

fn main() {}
