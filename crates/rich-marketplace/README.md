# rs-rich-marketplace

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/intuituive/mascot/crates/rs-rich-marketplace.svg" width="96" align="right" alt="Memo the elephant at a stall of plugin boxes">

The client side of the [rs-rich](https://github.com/buchochelliq-labs/rs-rich-cli)
plugin marketplace: it reads the marketplace's signed index and listings,
chooses a version the running host can load, and installs it. The contract
is the [marketplace design note](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/marketplace.md).
This crate is an rs-rich addition, not a port: Python `rich` has no plugins.
There is no terminal code here; `rich plugin` in rs-rich-cli prompts and
prints.

- **Keys.** `KeySet` holds one generation of the main key (it signs
  indexes) and the backup key (it signs only the next generation).
  `KeySet::walk` accepts later generations one at a time: signed by both
  keys, or by the backup key alone when it revokes a lost main key.
- **The index.** `verify_index` checks `index.json.minisig` with minisign's
  hashed `ED` algorithm only (the legacy `Ed` is refused), the key id
  before the signature, the trusted comment's serial, the `schema_version`,
  a rollback against the last serial accepted, and the expiry.
- **Listings.** `VerifiedIndex::read_listing` checks a listing file's
  SHA-256 against the index, then the schema's rules and the ones beyond
  it, the same as `scripts/validate_marketplace.py`, and returns a
  `VerifiedListing`: the only kind of listing that installs.
- **Resolution.** `resolve` picks the newest version that is not yanked and
  that the host loads, by the loaders' rules applied to the versions the
  host passes in (`Host::new`): this crate names none of the host's crates.
- **Install.** `Installer` installs a `VerifiedVersion` into an
  `InstallDir`: it downloads over HTTPS only through a `Transport`
  (`HttpsTransport`, ureq, behind the default `http` feature; or
  `MemoryTransport`), reads at most the declared size, checks the SHA-256,
  checks the artifact by kind, moves it into place atomically and writes
  the lockfile. A host can check a WASM module in its sandbox with its own
  `ArtifactChecker`.
- **Load.** `InstallDir::load` reads an installed file only after checking
  it against the lockfile: no network, and no index needed.
- **Agents.** An `agent` listing (a coding agent's ACP launch command) is
  never installed: `AgentList` records its verified command in
  `agents.json` for Cornacai, and the user installs the program.

The official trust root is compiled in: `KeySet::official()` is
generation 1 of the official keys, and later generations are reached from
it with `KeySet::walk`. A new root is compiled in only when both keys of a
generation are lost. A private marketplace passes its own root
(`KeySet::from_json`).

```rust,no_run
use std::time::SystemTime;

use rich_marketplace::semver::Version;
use rich_marketplace::{resolve, verify_index, Host, Installer, KeySet, Request, Transport};

/// Install the newest version of `id` this host loads. `index`,
/// `signature` and `listing` are the files fetched from the marketplace;
/// `transport` downloads (`HttpsTransport`, with the default `http`
/// feature).
fn install(
    transport: impl Transport,
    id: &str,
    index: &[u8],
    signature: &str,
    listing: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let keys = KeySet::official();
    let index = verify_index(&keys, index, signature, None, SystemTime::now())?;
    let listing = index.read_listing(id, listing)?;
    // The host's own versions: its rs-rich-plugin-api, runtime ABI and the
    // WASM capability kinds that ABI knows.
    let host = Host::new(Version::new(0, 1, 0), (1, 0), ["transform", "highlighter"]);
    let version = resolve(&listing, &host, &Request::Newest)?;
    let installer = Installer::new("plugins", transport, host);
    installer.install(&index, version, SystemTime::now())?;
    let bytes = installer.dir().load(id)?; // checked against the lockfile
    println!("{id}: {} bytes", bytes.len());
    Ok(())
}
```

The crate docs say what is verified and by whom, the promise each file
format makes, and where the crate ends and `rich plugin` begins.

## Features

| Feature | Default | What it adds |
|---|---|---|
| `http` | yes | `HttpsTransport`: downloads with ureq (rustls; the system's certificate store first, Mozilla's bundled roots only when it cannot be used), HTTPS only, redirects too. Off, the crate has the `Transport` trait and `MemoryTransport`, and does no network I/O. |

## Stability

The crate follows SemVer. Its API names no type of rs-rich-plugin-api or
rs-rich: a host passes its versions in, so a major of either is not a
major of this crate. Its one public dependency is `semver`, re-exported
whole, which follows semver 1.x: an incompatible `semver` major would be a
major of this crate. Every public type is `Send + Sync`. The file formats'
compatibility promises are in the crate docs, each pinned by a golden test.

## License

MIT
