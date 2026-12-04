#[derive(rich_ext::RichRecord)]
struct A {
    #[rich(style = "bodl")]
    a: u8,
    #[rich(colour = "red")]
    b: u8,
}
fn main() {}
