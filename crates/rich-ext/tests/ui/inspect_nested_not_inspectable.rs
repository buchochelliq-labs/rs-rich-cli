//! `#[inspect(nested)]` needs a field that is itself `Inspectable` (#951 item 9).
#[derive(Debug)]
struct Opaque;

#[derive(Debug, rich_ext::Inspectable)]
struct Holder {
    #[inspect(nested)]
    pub inner: Opaque,
}

fn main() {}
