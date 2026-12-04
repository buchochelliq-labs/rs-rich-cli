use rich_ext::Inspectable;

#[derive(Inspectable)]
union Bits {
    int: u32,
    float: f32,
}

fn main() {}
