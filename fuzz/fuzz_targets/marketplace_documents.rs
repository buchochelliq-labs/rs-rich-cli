//! rs-rich-marketplace's documents read as they arrive: a listing (then
//! each version checked against a host), a lockfile, `agents.json`, a
//! `keys-N.json` file, a `minisign.pub` file and a key id.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};
use rich_marketplace::semver::Version;
use rich_marketplace::{AgentList, Host, KeyId, KeySet, Listing, Lockfile, TrustedKey};

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(MAX_PARSE_INPUT)];
    if let Ok(listing) = Listing::parse_unverified(data) {
        let host = Host::new(
            Version::new(0, 1, 0),
            (1, 0),
            ["transform", "highlighter", "fence-markup", "fence-ansi"],
        );
        for version in listing.versions() {
            let _ = host.check(listing.kind(), version);
        }
    }
    let _ = AgentList::parse(data);
    let _ = Lockfile::parse(data);
    let _ = KeySet::from_json(data);
    let source = text(data, MAX_PARSE_INPUT);
    let _ = TrustedKey::from_minisign_pub(&source);
    let _ = TrustedKey::from_base64(&source);
    let _ = KeyId::parse(&source);
});
