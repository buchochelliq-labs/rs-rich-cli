//! The fixture marketplace, end to end: signed with the test keys in
//! `tests/fixtures/keys` (see `support/mod.rs` for how they were made).

mod support;

use std::fs;

use rich_marketplace::semver::Version;
use rich_marketplace::{
    AcceptedIndex, CheckError, FetchError, Incompatibility, IndexError, InstallError, Installer,
    KeyChainError, KeySet, Kind, LOCKFILE_NAME, ListingError, Lockfile, LockfileError,
    MemoryTransport, Request, ResolveError, Rotation, RotationKind, SignatureError, VerifiedIndex,
    resolve, verify_index,
};
use support::*;

const SERIAL: u64 = 42;

fn verified(market: &Marketplace) -> VerifiedIndex {
    let index = market.index(SERIAL);
    let signature = sign_index(&pair("gen1-main"), &index, SERIAL);
    verify_index(&generation_1(), &index, &signature, None, now())
        .expect("the fixture index verifies")
}

fn exact(version: &str) -> Request {
    Request::Exact(Version::parse(version).unwrap())
}

#[test]
#[ignore = "writes new test keys; run by hand to replace them"]
fn generate_test_keys() {
    let dir = keys_dir();
    fs::create_dir_all(&dir).unwrap();
    for name in KEY_NAMES {
        // Ed25519, as the published index's keys are; minisign's default is another.
        let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
            .unwrap();
        let public = pair.pk.to_box().unwrap().into_string();
        let secret = pair
            .sk
            .to_box(Some("rs-rich-marketplace TEST key: never trust it"))
            .unwrap()
            .into_string();
        fs::write(dir.join(format!("{name}.pub")), public).unwrap();
        fs::write(dir.join(format!("{name}.key")), secret).unwrap();
    }
}

#[test]
fn a_good_install_resolves_downloads_checks_and_locks() {
    let market = Marketplace::build();
    let index = verified(&market);
    assert_eq!(index.serial(), SERIAL);
    assert_eq!(index.listings().len(), 4);

    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    // 0.4.0 has a capability kind this host does not know, 0.3.0 needs ABI 2
    // and 0.2.1 is yanked: 0.2.0 is the newest candidate.
    let version = resolve(&listing, &host(), &Request::Newest).unwrap();
    assert_eq!(version.version().to_string(), "0.2.0");

    let root = temp_dir("good");
    let installer = Installer::new(&root, market.transport.clone(), host());
    let entry = installer.install(&index, version, now()).unwrap();
    assert_eq!(entry.path(), "shout/shout-0.2.0.wasm");
    assert_eq!(entry.index_serial(), SERIAL);
    assert_eq!(installer.dir().load("shout").unwrap(), shout_wasm("0.2.0"));

    // The lockfile records it, and reads back the same.
    let lock = Lockfile::load(&root.join(LOCKFILE_NAME)).unwrap();
    assert_eq!(lock.get("shout"), Some(&entry));
    assert!(lock.verify_all(&root).iter().all(|(_, r)| r.is_ok()));

    // A micro pack and a theme install through their own checks.
    for id in ["status", "solarized"] {
        let listing = index.read_listing(id, market.listing(id)).unwrap();
        let version = resolve(&listing, &host(), &Request::Newest).unwrap();
        installer.install(&index, version, now()).unwrap();
        installer.dir().load(id).unwrap();
    }
    assert_eq!(installer.dir().lockfile().unwrap().entries().count(), 3);

    // The micro pack is what a host's micro registry loads; a changed file
    // is left out.
    let packs = installer.dir().micro_packs().unwrap();
    assert_eq!(packs.len(), 1);
    assert!(packs[0].starts_with(&root) && packs[0].is_file());
    let original = fs::read(&packs[0]).unwrap();
    fs::write(&packs[0], b"changed").unwrap();
    assert!(installer.dir().micro_packs().unwrap().is_empty());
    fs::write(&packs[0], original).unwrap();

    // Nothing is left behind but the files and the lockfile.
    let mut names: Vec<_> = fs::read_dir(root.join("shout"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["shout-0.2.0.wasm"]);

    installer.dir().remove("shout").unwrap();
    assert!(!root.join("shout").exists());
    assert!(matches!(
        installer.dir().load("shout"),
        Err(LockfileError::NotInstalled(_))
    ));
}

#[test]
fn a_bad_hash_installs_nothing() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    let version = resolve(&listing, &host(), &exact("0.2.0")).unwrap();

    // The same size, other bytes.
    let mut body = shout_wasm("0.2.0");
    *body.last_mut().unwrap() ^= 1;
    let transport = MemoryTransport::new().with(version.artifact().url().to_string(), body);
    let root = temp_dir("bad-hash");
    let error = Installer::new(&root, transport, host())
        .install(&index, version, now())
        .unwrap_err();
    assert!(
        matches!(error, InstallError::HashMismatch { .. }),
        "{error}"
    );
    assert!(!root.join(LOCKFILE_NAME).exists());
    assert!(!root.join("shout").exists());
}

#[test]
fn the_declared_size_bounds_the_download() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    let version = resolve(&listing, &host(), &exact("0.2.0")).unwrap();
    let url = version.artifact().url().to_string();
    let root = temp_dir("size");

    let longer = [shout_wasm("0.2.0"), vec![0]].concat();
    let error = Installer::new(
        &root,
        MemoryTransport::new().with(url.clone(), longer),
        host(),
    )
    .install(&index, version, now())
    .unwrap_err();
    assert!(
        matches!(error, InstallError::Fetch(FetchError::TooLarge { .. })),
        "{error}"
    );

    let mut shorter = shout_wasm("0.2.0");
    shorter.pop();
    let error = Installer::new(&root, MemoryTransport::new().with(url, shorter), host())
        .install(&index, version, now())
        .unwrap_err();
    assert!(
        matches!(error, InstallError::SizeMismatch { .. }),
        "{error}"
    );
    assert!(!root.join(LOCKFILE_NAME).exists());
}

#[test]
fn a_bad_signature_is_refused() {
    let market = Marketplace::build();
    let index = market.index(SERIAL);
    let signature = sign_index(&pair("gen1-main"), &index, SERIAL);
    // One byte of the index changed after signing.
    let mut tampered = index.clone();
    let at = tampered.iter().position(|&b| b == b'5').unwrap();
    tampered[at] = b'6';
    let error = verify_index(&generation_1(), &tampered, &signature, None, now()).unwrap_err();
    assert_eq!(
        (error).to_string(),
        IndexError::Signature(SignatureError::Invalid).to_string()
    );

    // A trusted comment edited after signing (the signature covers it).
    let edited = signature.replace("serial=42", "serial=43");
    let error = verify_index(&generation_1(), &index, &edited, None, now()).unwrap_err();
    assert_eq!(
        (error).to_string(),
        IndexError::Signature(SignatureError::Invalid).to_string()
    );

    // A signature for another serial cannot be moved to this index.
    let other = sign_index(&pair("gen1-main"), &index, SERIAL + 1);
    let error = verify_index(&generation_1(), &index, &other, None, now()).unwrap_err();
    assert_eq!(
        (error).to_string(),
        IndexError::SerialMismatch {
            signed: SERIAL + 1,
            index: SERIAL
        }
        .to_string()
    );

    // A comment that is not the index's.
    let wrong = pair("gen1-main").sign(&index, "timestamp:1792540800");
    let error = verify_index(&generation_1(), &index, &wrong, None, now()).unwrap_err();
    assert!(matches!(error, IndexError::TrustedComment(_)), "{error}");

    assert_eq!(
        (verify_index(&generation_1(), &index, "not a signature", None, now()).unwrap_err())
            .to_string(),
        IndexError::Signature(SignatureError::Malformed).to_string()
    );
}

#[test]
fn a_wrong_key_id_is_refused_before_checking() {
    let market = Marketplace::build();
    let index = market.index(SERIAL);
    let main = pair("gen1-main").trusted.id();
    for signer in ["stranger", "gen1-backup"] {
        let key = pair(signer);
        let signature = sign_index(&key, &index, SERIAL);
        let error = verify_index(&generation_1(), &index, &signature, None, now()).unwrap_err();
        assert_eq!(
            (error).to_string(),
            IndexError::Signature(SignatureError::WrongKeyId {
                expected: main,
                found: key.trusted.id()
            })
            .to_string()
        );
    }
}

#[test]
fn a_rolled_back_serial_is_refused() {
    let market = Marketplace::build();
    let main = pair("gen1-main");
    let newer = market.index(SERIAL);
    let accepted = verify_index(
        &generation_1(),
        &newer,
        &sign_index(&main, &newer, SERIAL),
        None,
        now(),
    )
    .unwrap()
    .accepted();

    let older = market.index(SERIAL - 1);
    let error = verify_index(
        &generation_1(),
        &older,
        &sign_index(&main, &older, SERIAL - 1),
        Some(&accepted),
        now(),
    )
    .unwrap_err();
    assert_eq!(
        (error).to_string(),
        IndexError::Rollback {
            serial: SERIAL - 1,
            last: SERIAL
        }
        .to_string()
    );

    // The same serial again is fine with the same bytes, not with others.
    let again = verify_index(
        &generation_1(),
        &newer,
        &sign_index(&main, &newer, SERIAL),
        Some(&accepted),
        now(),
    );
    assert!(again.is_ok());
    let other = AcceptedIndex {
        serial: SERIAL,
        sha256: "0".repeat(64),
    };
    let error = verify_index(
        &generation_1(),
        &newer,
        &sign_index(&main, &newer, SERIAL),
        Some(&other),
        now(),
    )
    .unwrap_err();
    assert_eq!(
        (error).to_string(),
        IndexError::SerialReused { serial: SERIAL }.to_string()
    );
}

#[test]
fn an_expired_index_is_refused_for_resolving_and_installing() {
    let market = Marketplace::build();
    let index = market.index(SERIAL);
    let signature = sign_index(&pair("gen1-main"), &index, SERIAL);
    let error =
        verify_index(&generation_1(), &index, &signature, None, after_expiry()).unwrap_err();
    assert_eq!(
        (error).to_string(),
        IndexError::Expired {
            expires: "2026-11-01T00:00:00Z".into()
        }
        .to_string()
    );

    // An index verified while fresh and cached is refused for an install
    // once it expires, but what is installed still loads.
    let index = verified(&market);
    let listing = index
        .read_listing("solarized", market.listing("solarized"))
        .unwrap();
    let version = listing.verified_versions().next().unwrap();
    let root = temp_dir("expired");
    let installer = Installer::new(&root, market.transport.clone(), host());
    installer.install(&index, version, now()).unwrap();
    let error = installer
        .install(&index, version, after_expiry())
        .unwrap_err();
    assert!(
        matches!(error, InstallError::Index(IndexError::Expired { .. })),
        "{error}"
    );
    assert_eq!(installer.dir().load("solarized").unwrap(), THEME);
}

#[test]
fn a_yanked_version_is_never_chosen_or_installed() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    let error = resolve(&listing, &host(), &exact("0.2.1")).unwrap_err();
    assert_eq!(
        error,
        ResolveError::Yanked {
            id: "shout".into(),
            version: "0.2.1".into(),
            reason: "Drops combining marks; use 0.2.0.".into()
        }
    );
    let yanked = listing.version(&Version::parse("0.2.1").unwrap()).unwrap();
    let root = temp_dir("yanked");
    let error = Installer::new(&root, market.transport.clone(), host())
        .install(&index, yanked, now())
        .unwrap_err();
    assert!(
        matches!(error, InstallError::Resolve(ResolveError::Yanked { .. })),
        "{error}"
    );
    assert!(matches!(
        resolve(&listing, &host(), &exact("9.9.9")),
        Err(ResolveError::NoSuchVersion { .. })
    ));
}

#[test]
fn an_abi_the_host_cannot_load_is_skipped_or_refused() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    let host = host();

    let error = resolve(&listing, &host, &exact("0.3.0")).unwrap_err();
    assert_eq!(
        error,
        ResolveError::Incompatible {
            id: "shout".into(),
            version: "0.3.0".into(),
            reason: Incompatibility::Abi {
                required: (2, 0),
                host: (1, 0)
            }
        }
    );
    let error = resolve(&listing, &host, &exact("0.4.0")).unwrap_err();
    assert!(
        matches!(
            &error,
            ResolveError::Incompatible {
                reason: Incompatibility::UnknownCapability { kind },
                ..
            } if kind == "fence-svg"
        ),
        "{error}"
    );

    // Installing it anyway is refused before any download.
    let v030 = listing.version(&Version::parse("0.3.0").unwrap()).unwrap();
    let root = temp_dir("abi");
    let error = Installer::new(&root, MemoryTransport::new(), host.clone())
        .install(&index, v030, now())
        .unwrap_err();
    assert!(
        matches!(
            error,
            InstallError::Resolve(ResolveError::Incompatible { .. })
        ),
        "{error}"
    );

    // A host of ABI 2 takes 0.3.0, the newest version for its major.
    let abi2 = host.clone().abi_major(2);
    let chosen = resolve(&listing, &abi2, &Request::Newest).unwrap();
    assert_eq!(chosen.version().to_string(), "0.3.0");

    // A host older than every version is told a newer host is needed.
    let abi0 = host.clone().abi_major(0);
    assert_eq!(
        resolve(&listing, &abi0, &Request::Newest).unwrap_err(),
        ResolveError::NoCandidate {
            id: "shout".into(),
            newer_host_needed: Some("0.4.0".into())
        }
    );
}

#[test]
fn a_crate_is_listed_never_installed() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("mermaid", market.listing("mermaid"))
        .unwrap();
    assert_eq!(listing.kind(), Kind::Crate);
    assert_eq!(listing.crate_info().unwrap().name(), "rs-rich-mermaid");
    let version = resolve(&listing, &host(), &Request::Newest).unwrap();
    let error = Installer::new(temp_dir("crate"), MemoryTransport::new(), host())
        .install(&index, version, now())
        .unwrap_err();
    assert!(
        matches!(
            error,
            InstallError::NotInstallable {
                kind: Kind::Crate,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn listings_are_checked_against_the_index() {
    let market = Marketplace::build();
    let index = verified(&market);
    let mut changed = market.listing("shout").to_vec();
    changed.push(b'\n');
    assert!(matches!(
        index.read_listing("shout", &changed),
        Err(ListingError::HashMismatch { .. })
    ));
    assert!(matches!(
        index.read_listing("status", market.listing("shout")),
        Err(ListingError::HashMismatch { .. })
    ));
    assert_eq!(
        (index.read_listing("nothing", b"{}").unwrap_err()).to_string(),
        ListingError::NotInIndex("nothing".into()).to_string()
    );
}

#[test]
fn artifacts_are_checked_by_kind() {
    let root = temp_dir("kind");

    // A micro pack whose pack.json names another pack. Its listing is
    // rebuilt so the hash and size match; the check by kind still refuses.
    let mut market = Marketplace::build();
    market.replace_artifact("status", 0, pack_zip("other", "1.0.0"));
    market.replace_artifact("solarized", 0, b"no styles section\n".to_vec());
    let index = verified(&market);
    let listing = index
        .read_listing("status", market.listing("status"))
        .unwrap();
    let version = listing.verified_versions().next().unwrap();
    let error = Installer::new(&root, market.transport.clone(), host())
        .install(&index, version, now())
        .unwrap_err();
    assert!(
        matches!(
            error,
            InstallError::Check(CheckError::ManifestMismatch {
                field: "pack name",
                ..
            })
        ),
        "{error}"
    );

    // A theme that does not parse.
    let listing = index
        .read_listing("solarized", market.listing("solarized"))
        .unwrap();
    let version = listing.verified_versions().next().unwrap();
    let error = Installer::new(&root, market.transport.clone(), host())
        .install(&index, version, now())
        .unwrap_err();
    assert!(
        matches!(error, InstallError::Check(CheckError::Theme { .. })),
        "{error}"
    );

    // A host's own WASM check (the sandbox, in the CLI) replaces the header check.
    struct Refuse;
    impl rich_marketplace::ArtifactChecker for Refuse {
        fn check_wasm(
            &self,
            _: &[u8],
            expected: &rich_marketplace::WasmExpectation<'_>,
        ) -> Result<(), CheckError> {
            Err(CheckError::host(format!(
                "{} refused by the host",
                expected.id
            )))
        }
    }
    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    let version = resolve(&listing, &host(), &Request::Newest).unwrap();
    let error = Installer::new(&root, market.transport.clone(), host())
        .checker(Refuse)
        .install(&index, version, now())
        .unwrap_err();
    assert!(
        matches!(error, InstallError::Check(CheckError::Host(_))),
        "{error}"
    );
    assert!(!root.join(LOCKFILE_NAME).exists());
}

#[test]
fn a_file_changed_on_disk_does_not_load() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("shout", market.listing("shout"))
        .unwrap();
    let version = resolve(&listing, &host(), &Request::Newest).unwrap();
    let root = temp_dir("lock");
    let installer = Installer::new(&root, market.transport.clone(), host());
    let entry = installer.install(&index, version, now()).unwrap();

    let file = entry.file(&root);
    let mut bytes = fs::read(&file).unwrap();
    bytes[9] ^= 0xff;
    fs::write(&file, &bytes).unwrap();
    let error = installer.dir().load("shout").unwrap_err();
    assert!(matches!(error, LockfileError::Mismatch { .. }), "{error}");
    let report = installer.dir().lockfile().unwrap().verify_all(&root);
    assert!(matches!(report[0].1, Err(LockfileError::Mismatch { .. })));

    fs::remove_file(&file).unwrap();
    assert!(matches!(
        installer.dir().load("shout"),
        Err(LockfileError::Missing { .. })
    ));
}

#[test]
fn a_planned_rotation_is_signed_by_both_keys() {
    let (main1, backup1, main2, backup2) = (
        pair("gen1-main"),
        pair("gen1-backup"),
        pair("gen2-main"),
        pair("gen2-backup"),
    );
    let next = keys_json(2, &main2, &backup2, &[]);
    let comment = "rs-rich-marketplace keys generation=2";
    let (main_sig, backup_sig) = (main1.sign(&next, comment), backup1.sign(&next, comment));
    let (keys, kinds) = generation_1()
        .walk([Rotation::new(&next, &backup_sig).main_signature(Some(&main_sig))])
        .unwrap();
    assert_eq!(kinds, [RotationKind::Planned]);
    assert_eq!(keys.generation(), 2);
    assert_eq!(keys.main().id(), main2.trusted.id());
    // It round-trips, so a client can store the newest generation.
    assert_eq!(KeySet::from_json(keys.to_json().as_bytes()).unwrap(), keys);

    // The index now verifies with the new main key only.
    let market = Marketplace::build();
    let index = market.index(SERIAL);
    assert!(
        verify_index(
            &keys,
            &index,
            &sign_index(&main2, &index, SERIAL),
            None,
            now()
        )
        .is_ok()
    );
    let old = verify_index(
        &keys,
        &index,
        &sign_index(&main1, &index, SERIAL),
        None,
        now(),
    );
    assert!(matches!(
        old,
        Err(IndexError::Signature(SignatureError::WrongKeyId { .. }))
    ));

    // Signed by the main key twice (no backup signature): refused.
    let error = generation_1()
        .rotate(Rotation::new(&next, &main_sig).main_signature(Some(&main_sig)))
        .unwrap_err();
    assert!(
        matches!(
            error,
            KeyChainError::Signature {
                which: "backup",
                source: SignatureError::WrongKeyId { .. },
                ..
            }
        ),
        "{error}"
    );

    // A generation that skips one, or a signature moved from another
    // generation, is refused.
    let skip = keys_json(3, &main2, &backup2, &[]);
    let error = generation_1()
        .rotate(
            Rotation::new(&skip, &backup1.sign(&skip, comment))
                .main_signature(Some(&main1.sign(&skip, comment))),
        )
        .unwrap_err();
    assert_eq!(
        (error).to_string(),
        KeyChainError::GenerationOrder {
            expected: 2,
            found: 3
        }
        .to_string()
    );
    let moved = "rs-rich-marketplace keys generation=3";
    let error = generation_1()
        .rotate(
            Rotation::new(&next, &backup1.sign(&next, moved))
                .main_signature(Some(&main1.sign(&next, moved))),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            KeyChainError::Signature {
                source: SignatureError::TrustedComment { .. },
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn the_backup_key_alone_replaces_a_lost_main_key() {
    let (main1, backup1, main2, backup2) = (
        pair("gen1-main"),
        pair("gen1-backup"),
        pair("gen2-main"),
        pair("gen2-backup"),
    );
    let comment = "rs-rich-marketplace keys generation=2";

    // Revokes the old main key and keeps the backup: accepted, and said.
    let next = keys_json(2, &main2, &backup1, &[&main1]);
    let backup_sig = backup1.sign(&next, comment);
    let (keys, kinds) = generation_1()
        .walk([Rotation::new(&next, &backup_sig).main_signature(None)])
        .unwrap();
    assert_eq!(
        kinds,
        [RotationKind::MainKeyReplaced {
            revoked: main1.trusted.id()
        }]
    );
    assert!(keys.revoked().contains(&main1.trusted.id()));

    // The leaked main key's indexes are refused from now on.
    let market = Marketplace::build();
    let index = market.index(SERIAL);
    let leaked = verify_index(
        &keys,
        &index,
        &sign_index(&main1, &index, SERIAL),
        None,
        now(),
    );
    assert!(matches!(
        leaked,
        Err(IndexError::Signature(SignatureError::WrongKeyId { .. }))
    ));
    assert!(
        verify_index(
            &keys,
            &index,
            &sign_index(&main2, &index, SERIAL),
            None,
            now()
        )
        .is_ok()
    );

    // The backup key alone may not skip the revocation…
    let quiet = keys_json(2, &main2, &backup1, &[]);
    let error = generation_1()
        .rotate(Rotation::new(&quiet, &backup1.sign(&quiet, comment)))
        .unwrap_err();
    assert_eq!(
        (error).to_string(),
        KeyChainError::MainSignatureRequired { generation: 2 }.to_string()
    );

    // …nor replace itself.
    let swap = keys_json(2, &main2, &backup2, &[&main1]);
    let error = generation_1()
        .rotate(Rotation::new(&swap, &backup1.sign(&swap, comment)))
        .unwrap_err();
    assert_eq!(
        (error).to_string(),
        KeyChainError::BackupReplacedWithoutMain { generation: 2 }.to_string()
    );

    // And the main key alone (a leaked one) cannot rotate at all.
    let error = generation_1()
        .rotate(
            Rotation::new(&next, &main1.sign(&next, comment))
                .main_signature(Some(&main1.sign(&next, comment))),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            KeyChainError::Signature {
                which: "backup",
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn keys_files_are_checked() {
    let (main1, backup1) = (pair("gen1-main"), pair("gen1-backup"));
    let good = keys_json(1, &main1, &backup1, &[]);
    assert_eq!(KeySet::from_json(&good).unwrap(), generation_1());

    let text = String::from_utf8(good).unwrap();
    let wrong_id = text.replacen(&main1.trusted.id().to_string(), "0123456789ABCDEF", 1);
    assert!(matches!(
        KeySet::from_json(wrong_id.as_bytes()),
        Err(KeyChainError::BadKeysFile { .. })
    ));
    let same = keys_json(1, &main1, &main1, &[]);
    assert!(KeySet::from_json(&same).is_err());
    let v2 = text.replacen("\"schema_version\": 1", "\"schema_version\": 2", 1);
    assert!(matches!(
        KeySet::from_json(v2.as_bytes()),
        Err(KeyChainError::UnsupportedSchema(2))
    ));
}

#[test]
fn a_listing_installs_only_through_the_index_it_was_read_through() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("solarized", market.listing("solarized"))
        .unwrap();
    assert_eq!(listing.index_serial(), SERIAL);
    assert_eq!(listing.index_sha256(), index.sha256());
    let version = resolve(&listing, &host(), &Request::Newest).unwrap();

    // Another verified index (a later serial) names the same listing, but
    // the listing was not read through it.
    let newer = market.index(SERIAL + 1);
    let newer = verify_index(
        &generation_1(),
        &newer,
        &sign_index(&pair("gen1-main"), &newer, SERIAL + 1),
        None,
        now(),
    )
    .unwrap();
    let root = temp_dir("other-index");
    let installer = Installer::new(&root, market.transport.clone(), host());
    let error = installer.install(&newer, version, now()).unwrap_err();
    assert!(
        matches!(
            error,
            InstallError::OtherIndex {
                listing_serial: SERIAL,
                index_serial: 43,
                ..
            }
        ),
        "{error}"
    );
    assert!(!root.join(LOCKFILE_NAME).exists());
    // Through its own index it installs.
    installer.install(&index, version, now()).unwrap();
}

/// The calls that relax a check (a host's own `Transport` and
/// `ArtifactChecker`) never relax the SHA-256: whatever a transport returns
/// and whatever a checker accepts, bytes other than the listed ones are
/// refused before anything is written, for every kind that installs.
#[test]
fn the_hash_check_runs_behind_any_transport_and_checker() {
    /// Serves anything, of exactly the size asked for, and never refuses.
    struct Anything;
    impl rich_marketplace::Transport for Anything {
        fn get(&self, _: &str, max_bytes: u64) -> Result<Vec<u8>, FetchError> {
            Ok(vec![b'x'; max_bytes as usize])
        }
    }
    /// Accepts every artifact.
    struct AcceptAll;
    impl rich_marketplace::ArtifactChecker for AcceptAll {
        fn check_wasm(
            &self,
            _: &[u8],
            _: &rich_marketplace::WasmExpectation<'_>,
        ) -> Result<(), CheckError> {
            Ok(())
        }
        fn check_micro_pack(&self, _: &[u8], _: &str, _: &str) -> Result<(), CheckError> {
            Ok(())
        }
        fn check_theme(&self, _: &[u8]) -> Result<(), CheckError> {
            Ok(())
        }
    }
    let market = Marketplace::build();
    let index = verified(&market);
    for id in ["shout", "status", "solarized"] {
        let listing = index.read_listing(id, market.listing(id)).unwrap();
        let version = resolve(&listing, &host(), &Request::Newest).unwrap();
        let root = temp_dir("any-transport");
        let error = Installer::new(&root, Anything, host())
            .checker(AcceptAll)
            .install(&index, version, now())
            .unwrap_err();
        assert!(
            matches!(error, InstallError::HashMismatch { .. }),
            "{id}: {error}"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0, "{id}");
        // A transport that serves the listed bytes, and the same checker,
        // installs: the checker only relaxes the check by kind.
        Installer::new(&root, market.transport.clone(), host())
            .checker(AcceptAll)
            .install(&index, version, now())
            .unwrap();
    }
}

#[test]
fn a_micro_pack_is_compatible_within_the_host_schema_range() {
    let market = Marketplace::build();
    let index = verified(&market);
    let listing = index
        .read_listing("status", market.listing("status"))
        .unwrap();
    // The status pack requires schema 1.
    assert!(resolve(&listing, &host(), &Request::Newest).is_ok());
    // A host that reads schemas 1 and 2 still takes it.
    let both = host().micro_schemas(1..=2);
    assert_eq!(both.micro_schema, 2);
    assert!(resolve(&listing, &both, &Request::Newest).is_ok());
    // A host that reads only schema 2 does not.
    let newer = host().micro_schemas(2..=2);
    assert!(resolve(&listing, &newer, &Request::Newest).is_err());
    assert_eq!(
        rich_marketplace::MICRO_SCHEMA_VERSIONS,
        1..=rich_marketplace::MICRO_SCHEMA_VERSION
    );
}
