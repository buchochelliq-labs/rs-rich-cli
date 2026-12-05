//! Every public type is `Send + Sync` (#953 item 19), asserted at compile
//! time as the other stable crates' are. Losing either on a type listed
//! here is a breaking change, so it fails this test's build rather than
//! passing unnoticed. `Installer` is generic: it is `Send + Sync` when its
//! transport and checker are, as these are.

#![allow(dead_code)]

use rich_marketplace::{
    AcceptedIndex, AgentInfo, AgentList, AgentsError, Artifact, BuiltinChecks, Capability,
    CheckError, CrateInfo, FetchError, Host, Incompatibility, IndexEntry, IndexError, InstallDir,
    InstallError, Installer, KeyChainError, KeyId, KeySet, Kind, ListedAgent, ListedVersion,
    Listing, ListingError, LockEntry, Lockfile, LockfileError, MemoryTransport, Recommended,
    Request, Requires, ResolveError, Rotation, RotationKind, SignatureError, Tier, TrustedKey,
    VerifiedIndex, VerifiedListing, VerifiedVersion, WasmExpectation, WasmManifest,
};

fn send_sync<T: Send + Sync>() {}

#[test]
fn every_public_type_is_send_and_sync() {
    // Keys and the index.
    send_sync::<KeySet>();
    send_sync::<TrustedKey>();
    send_sync::<KeyId>();
    send_sync::<Rotation<'static>>();
    send_sync::<RotationKind>();
    send_sync::<VerifiedIndex>();
    send_sync::<IndexEntry>();
    send_sync::<AcceptedIndex>();
    // Listings and resolution.
    send_sync::<Listing>();
    send_sync::<VerifiedListing>();
    send_sync::<VerifiedVersion<'static>>();
    send_sync::<ListedVersion>();
    send_sync::<Artifact>();
    send_sync::<Capability>();
    send_sync::<CrateInfo>();
    send_sync::<AgentInfo>();
    send_sync::<Recommended>();
    send_sync::<Kind>();
    send_sync::<Tier>();
    send_sync::<Requires>();
    send_sync::<Host>();
    send_sync::<Request>();
    // Installing and what is installed.
    send_sync::<InstallDir>();
    send_sync::<Installer<MemoryTransport>>();
    #[cfg(feature = "http")]
    send_sync::<Installer<rich_marketplace::HttpsTransport>>();
    send_sync::<BuiltinChecks>();
    send_sync::<MemoryTransport>();
    send_sync::<WasmExpectation<'static>>();
    send_sync::<WasmManifest<'static>>();
    send_sync::<Lockfile>();
    send_sync::<LockEntry>();
    send_sync::<AgentList>();
    send_sync::<ListedAgent>();
    // Errors.
    send_sync::<SignatureError>();
    send_sync::<KeyChainError>();
    send_sync::<IndexError>();
    send_sync::<ListingError>();
    send_sync::<Incompatibility>();
    send_sync::<ResolveError>();
    send_sync::<FetchError>();
    send_sync::<CheckError>();
    send_sync::<LockfileError>();
    send_sync::<InstallError>();
    send_sync::<AgentsError>();
}
