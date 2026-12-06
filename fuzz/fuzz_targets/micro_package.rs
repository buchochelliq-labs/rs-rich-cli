//! rs-rich-micro's package reader: the bytes as a `.richmicro` archive (a
//! package or a pack), read with the default limits, and every image of
//! what loads read back as drawing reads it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::MAX_PARSE_INPUT;
use rich_micro::package::{Loaded, load};
use rich_micro::{Layer, MicroAsset, PackageLimits};

fn read_back(asset: &MicroAsset, limits: &PackageLimits) {
    for image in asset.variants().iter() {
        let _ = asset.read_variant(image, limits);
    }
}

fuzz_target!(|data: &[u8]| {
    // The reader takes a path: one file per process, rewritten each run.
    let path =
        std::env::temp_dir().join(format!("rich-fuzz-micro-{}.richmicro", std::process::id()));
    let data = &data[..data.len().min(MAX_PARSE_INPUT)];
    if std::fs::write(&path, data).is_err() {
        return;
    }
    let limits = PackageLimits::default();
    match load(&path, Layer::User, &limits) {
        Ok(Loaded::Package(asset)) => read_back(&asset, &limits),
        Ok(Loaded::Pack(pack)) => {
            for asset in &pack.assets {
                read_back(asset, &limits);
            }
            for rejected in &pack.rejected {
                let _ = rejected.error.to_string();
            }
        }
        Ok(_) => {}
        Err(error) => {
            let _ = error.to_string();
        }
    }
});
