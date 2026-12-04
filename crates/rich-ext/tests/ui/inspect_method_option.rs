//! `#[inspect(…)]` on a method takes only `skip` (#951 item 9).
struct Point;

#[rich_ext::inspect]
impl Point {
    #[inspect(rename = "y")]
    pub fn x(&self) -> i32 {
        1
    }

    #[inspect(hide)]
    pub fn y(&self) -> i32 {
        2
    }
}

fn main() {}
