use rich_ext::Inspectable;

#[derive(Inspectable)]
#[inspect(methods)]
struct Point {
    pub x: i32,
}

fn main() {}
