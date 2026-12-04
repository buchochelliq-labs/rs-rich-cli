//! `#[derive(Inspectable)]` refuses an enum with no variants (#951 item 9).
#[derive(rich_ext::Inspectable)]
enum Never {}

fn main() {}
