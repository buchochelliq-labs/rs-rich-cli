use rich_ext::Inspectable;

#[derive(Inspectable)]
struct Point {
    #[inspect(rename = "y")]
    pub x: i32,
}

#[derive(Inspectable)]
struct Both {
    #[inspect(skip, nested)]
    pub x: i32,
}

#[derive(Inspectable)]
#[inspect(title = "no")]
struct Titled;

fn main() {}
