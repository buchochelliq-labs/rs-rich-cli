//! `richf!` and `markup!` input errors (#951 item 9).
fn main() {
    let x = 1;
    let _ = rich_ext::richf!(other["app.title"], "[app.title]x[/]");
    let _ = rich_ext::markup!(other["app.title"], "[app.title]x[/]");
    let _ = rich_ext::richf!("a }");
    let _ = rich_ext::richf!("a {x");
    let _ = rich_ext::richf!("{:.*}", 2, 1.5);
    let _ = rich_ext::richf!("{a} {}", a = 1, x);
    let _ = rich_ext::richf!("{} {1}", x);
    let _ = rich_ext::richf!("[bold]x[/]", n = 1);
}
