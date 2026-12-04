use rich_ext::Inspectable;

struct Opaque;

#[derive(Inspectable)]
struct Holder {
    pub id: u8,
    pub handle: Opaque,
}

fn main() {}
