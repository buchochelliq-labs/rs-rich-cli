//! `index.json` and its signature: every listing's SHA-256, a serial that
//! only grows, and an expiry, signed by the current main key.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::time::SystemTime;

use semver::Version;

use serde_json::Value;

use crate::error::{IndexError, ListingError};
use crate::keys::{KeyId, KeySet, ParsedSignature};
use crate::listing::{ListedVersion, Listing};
use crate::util::{is_lower_hex, parse_json, parse_timestamp, sha256_hex, unix_seconds};

/// The only index format this release reads.
pub const INDEX_SCHEMA_VERSION: u64 = 1;

/// The trusted comment prefix of `index.json.minisig`; the serial follows.
pub const INDEX_COMMENT_PREFIX: &str = "rs-rich-marketplace index serial=";

/// What a client remembers of the last index it accepted, to refuse a
/// rollback: its serial and the SHA-256 of its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AcceptedIndex {
    /// The index's serial.
    pub serial: u64,
    /// The lowercase hex SHA-256 of its bytes.
    pub sha256: String,
}

/// One listing the index names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    path: String,
    sha256: String,
}

impl IndexEntry {
    /// `packages/<id>.json`, relative to the index.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The listing file's SHA-256, lowercase hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// A listing read through a [`VerifiedIndex`]: its bytes hash to what the
/// index records and it is filed under its own id. Only
/// [`VerifiedIndex::read_listing`] makes one, and nothing changes it, so an
/// installer or the agents list that takes one (through a
/// [`VerifiedVersion`]) knows the listing is the one the index pinned.
///
/// It reads as the [`Listing`] it holds. A [`Listing`] from
/// [`Listing::parse_unverified`] is not one, and does not install:
///
/// ```compile_fail
/// # use rich_marketplace::{Installer, Listing, VerifiedIndex, Transport};
/// # fn f(index: &VerifiedIndex, installer: Installer<impl Transport>, bytes: &[u8]) {
/// let draft = Listing::parse_unverified(bytes).unwrap();
/// let version = &draft.versions()[0];
/// installer.install(index, version, std::time::SystemTime::now());
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedListing {
    listing: Listing,
    index_serial: u64,
    index_sha256: String,
}

impl VerifiedListing {
    /// The listing.
    pub fn listing(&self) -> &Listing {
        &self.listing
    }

    /// The serial of the index it was read through.
    pub fn index_serial(&self) -> u64 {
        self.index_serial
    }

    /// The SHA-256 of the index it was read through.
    pub fn index_sha256(&self) -> &str {
        &self.index_sha256
    }

    /// The listed version equal to `version` by SemVer precedence.
    pub fn version(&self, version: &Version) -> Option<VerifiedVersion<'_>> {
        self.listing
            .version(version)
            .map(|v| VerifiedVersion::new(self, v))
    }

    /// Every version ever listed, newest first.
    pub fn verified_versions(&self) -> impl Iterator<Item = VerifiedVersion<'_>> {
        self.listing
            .versions()
            .iter()
            .map(|v| VerifiedVersion::new(self, v))
    }
}

#[cfg(test)]
impl VerifiedListing {
    /// A listing as if read through `index`, for the crate's own tests.
    pub(crate) fn for_tests(listing: Listing, index: &VerifiedIndex) -> Self {
        VerifiedListing {
            listing,
            index_serial: index.serial,
            index_sha256: index.sha256.clone(),
        }
    }
}

impl Deref for VerifiedListing {
    type Target = Listing;

    fn deref(&self) -> &Listing {
        &self.listing
    }
}

/// One version of a [`VerifiedListing`], borrowed from it: what
/// [`resolve`](crate::resolve) and [`VerifiedListing::version`] return, and
/// what [`Installer::install`](crate::Installer::install) and
/// [`AgentList::add`](crate::AgentList::add) take.
///
/// It reads as the [`ListedVersion`] it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedVersion<'a> {
    listing: &'a VerifiedListing,
    version: &'a ListedVersion,
}

impl<'a> VerifiedVersion<'a> {
    pub(crate) fn new(listing: &'a VerifiedListing, version: &'a ListedVersion) -> Self {
        VerifiedVersion { listing, version }
    }

    /// The verified listing it is a version of.
    pub fn listing(&self) -> &'a VerifiedListing {
        self.listing
    }

    /// The version itself.
    pub fn listed(&self) -> &'a ListedVersion {
        self.version
    }
}

impl Deref for VerifiedVersion<'_> {
    type Target = ListedVersion;

    fn deref(&self) -> &ListedVersion {
        self.version
    }
}

/// An index whose signature, key, serial, schema and expiry were checked.
#[derive(Clone, Debug)]
pub struct VerifiedIndex {
    serial: u64,
    generated: String,
    expires: String,
    expires_at: i64,
    sha256: String,
    key_id: KeyId,
    listings: BTreeMap<String, IndexEntry>,
}

/// Verify `index.json` (`index_bytes`) and `index.json.minisig`
/// (`signature`) against the current generation's main key.
///
/// In order: the signature's algorithm (the legacy `Ed` is refused) and key
/// id, the signature, the trusted comment's serial, the index's
/// `schema_version` and shape, that the serials agree, the serial against
/// `last` (the last index accepted: an older serial, or the same serial with
/// other bytes, is refused), and the expiry against `now`.
///
/// # Security
///
/// `last: None` skips the rollback check: use it only for a marketplace
/// never opened before, and keep [`VerifiedIndex::accepted`] to pass next
/// time (rs-rich-cli keeps one per trust root). `now` is the caller's
/// clock: a host passes `SystemTime::now()`; a past time accepts an index
/// that has expired.
///
/// ```
/// # let read = |name: &str| {
/// #     std::fs::read(format!("{}/tests/formats/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
/// # };
/// use std::time::{Duration, UNIX_EPOCH};
/// use rich_marketplace::{verify_index, IndexError, KeySet};
///
/// let keys = KeySet::from_json(&read("keys/keys-1.json")).unwrap();
/// let (bytes, signature) = (read("index.json"), String::from_utf8(read("index.json.minisig")).unwrap());
/// let now = UNIX_EPOCH + Duration::from_secs(1_792_540_800); // 2026-10-21
/// let index = verify_index(&keys, &bytes, &signature, None, now)?;
/// assert_eq!(index.serial(), 7);
///
/// // Remembered, it refuses an older index next time; and an index is
/// // refused once it expires.
/// let last = index.accepted();
/// assert!(verify_index(&keys, &bytes, &signature, Some(&last), now).is_ok());
/// let later = UNIX_EPOCH + Duration::from_secs(1_793_577_600); // 2026-11-02
/// assert!(matches!(
///     verify_index(&keys, &bytes, &signature, Some(&last), later),
///     Err(IndexError::Expired { .. })
/// ));
/// # Ok::<(), IndexError>(())
/// ```
pub fn verify_index(
    keys: &KeySet,
    index_bytes: &[u8],
    signature: &str,
    last: Option<&AcceptedIndex>,
    now: SystemTime,
) -> Result<VerifiedIndex, IndexError> {
    let parsed = ParsedSignature::parse(signature).map_err(IndexError::Signature)?;
    let main = keys.main();
    if keys.revoked().contains(&parsed.key_id()) || parsed.key_id() != main.id() {
        return Err(IndexError::Signature(
            crate::error::SignatureError::WrongKeyId {
                expected: main.id(),
                found: parsed.key_id(),
            },
        ));
    }
    // The comment is checked against itself first, so a valid signature
    // over a wrong comment is still refused (by the serial check below).
    let comment = parsed.trusted_comment().to_string();
    main.verify(index_bytes, &parsed, &comment)
        .map_err(IndexError::Signature)?;
    let signed = comment
        .strip_prefix(INDEX_COMMENT_PREFIX)
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0'))
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or_else(|| IndexError::TrustedComment(comment.clone()))?;

    let mut index = parse_index(index_bytes)?;
    if index.serial != signed {
        return Err(IndexError::SerialMismatch {
            signed,
            index: index.serial,
        });
    }
    index.sha256 = sha256_hex(index_bytes);
    index.key_id = parsed.key_id();
    if let Some(last) = last {
        if index.serial < last.serial {
            return Err(IndexError::Rollback {
                serial: index.serial,
                last: last.serial,
            });
        }
        if index.serial == last.serial && index.sha256 != last.sha256 {
            return Err(IndexError::SerialReused {
                serial: index.serial,
            });
        }
    }
    index.check_fresh(now)?;
    Ok(index)
}

fn parse_index(bytes: &[u8]) -> Result<VerifiedIndex, IndexError> {
    let invalid = |message: String| IndexError::invalid(message);
    let value = parse_json(bytes).map_err(|e| IndexError::Invalid {
        message: e.message,
        source: e.source,
    })?;
    let map = value
        .as_object()
        .ok_or_else(|| invalid("not a JSON object".into()))?;
    match map.get("schema_version") {
        Some(v) if v.as_u64() == Some(INDEX_SCHEMA_VERSION) => {}
        Some(v) => match v.as_u64() {
            Some(other) => return Err(IndexError::UnsupportedSchema(other)),
            None => return Err(invalid("schema_version: not an integer".into())),
        },
        None => return Err(invalid("schema_version: missing".into())),
    }
    let serial = map
        .get("serial")
        .and_then(Value::as_u64)
        .filter(|&n| n >= 1)
        .ok_or_else(|| invalid("serial: missing or not a positive integer".into()))?;
    let time = |key: &str| -> Result<(String, i64), IndexError> {
        let text = map
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("{key}: missing or not a string")))?;
        let seconds = parse_timestamp(text).ok_or_else(|| {
            invalid(format!(
                "{key}: not a UTC time YYYY-MM-DDTHH:MM:SSZ: {text:?}"
            ))
        })?;
        Ok((text.to_string(), seconds))
    };
    let (generated, generated_at) = time("generated")?;
    let (expires, expires_at) = time("expires")?;
    if expires_at <= generated_at {
        return Err(invalid("expires is not after generated".into()));
    }
    let entries = map
        .get("listings")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("listings: missing or not an object".into()))?;
    let mut listings = BTreeMap::new();
    for (id, entry) in entries {
        let at = format!("listings.{id}");
        if !crate::util::is_valid_name(id) {
            return Err(invalid(format!("{at}: not a valid package id")));
        }
        let entry = entry
            .as_object()
            .ok_or_else(|| invalid(format!("{at}: not an object")))?;
        let path = entry
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("{at}.path: missing or not a string")))?;
        if path != format!("packages/{id}.json") {
            return Err(invalid(format!("{at}.path: must be packages/{id}.json")));
        }
        let sha256 = entry
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|s| is_lower_hex(s, 64))
            .ok_or_else(|| invalid(format!("{at}.sha256: not 64 lowercase hex digits")))?;
        listings.insert(
            id.clone(),
            IndexEntry {
                path: path.to_string(),
                sha256: sha256.to_string(),
            },
        );
    }
    Ok(VerifiedIndex {
        serial,
        generated,
        expires,
        expires_at,
        sha256: String::new(),
        key_id: KeyId::from_bytes([0; 8]),
        listings,
    })
}

#[cfg(test)]
impl VerifiedIndex {
    /// An index at `serial` naming `ids`, for the crate's own tests.
    pub(crate) fn for_tests<'a>(serial: u64, ids: impl IntoIterator<Item = &'a str>) -> Self {
        VerifiedIndex {
            serial,
            generated: "2026-10-01T00:00:00Z".into(),
            expires: "2999-01-01T00:00:00Z".into(),
            expires_at: i64::MAX,
            sha256: "0".repeat(64),
            key_id: KeyId::from_bytes([0; 8]),
            listings: ids
                .into_iter()
                .map(|id| {
                    let entry = IndexEntry {
                        path: format!("packages/{id}.json"),
                        sha256: "0".repeat(64),
                    };
                    (id.to_string(), entry)
                })
                .collect(),
        }
    }
}

impl VerifiedIndex {
    /// The serial.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// When it was generated, as written (`2026-10-20T12:00:00Z`).
    pub fn generated(&self) -> &str {
        &self.generated
    }

    /// When it expires, as written.
    pub fn expires(&self) -> &str {
        &self.expires
    }

    /// The SHA-256 of the index's bytes.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The key that signed it.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }

    /// What to remember of it, to refuse a rollback next time.
    pub fn accepted(&self) -> AcceptedIndex {
        AcceptedIndex {
            serial: self.serial,
            sha256: self.sha256.clone(),
        }
    }

    /// Every listing, by id.
    pub fn listings(&self) -> &BTreeMap<String, IndexEntry> {
        &self.listings
    }

    /// One listing's entry.
    pub fn entry(&self, id: &str) -> Option<&IndexEntry> {
        self.listings.get(id)
    }

    /// Refuse an index past its expiry, for anything that resolves or
    /// installs. Loading what is installed never needs this.
    ///
    /// # Security
    ///
    /// `now` is the caller's clock; a host passes `SystemTime::now()`.
    pub fn check_fresh(&self, now: SystemTime) -> Result<(), IndexError> {
        if unix_seconds(now) >= self.expires_at {
            return Err(IndexError::Expired {
                expires: self.expires.clone(),
            });
        }
        Ok(())
    }

    /// Read the listing filed as `id` from its file's bytes: its SHA-256
    /// against the index, then the format and the rules beyond the schema,
    /// then that its `id` is `id`. The only way to make a
    /// [`VerifiedListing`].
    ///
    /// ```
    /// # let read = |name: &str| {
    /// #     std::fs::read(format!("{}/tests/formats/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    /// # };
    /// # use std::time::{Duration, UNIX_EPOCH};
    /// # use rich_marketplace::{verify_index, KeySet};
    /// # let keys = KeySet::from_json(&read("keys/keys-1.json")).unwrap();
    /// # let signature = String::from_utf8(read("index.json.minisig")).unwrap();
    /// # let now = UNIX_EPOCH + Duration::from_secs(1_792_540_800);
    /// # let index = verify_index(&keys, &read("index.json"), &signature, None, now).unwrap();
    /// use rich_marketplace::{Kind, ListingError};
    ///
    /// let listing = index.read_listing("lumis", &read("packages/lumis.json"))?;
    /// assert_eq!(listing.kind(), Kind::Crate);
    /// assert_eq!(listing.index_serial(), index.serial());
    /// // Other bytes than the index pinned are refused.
    /// assert!(matches!(
    ///     index.read_listing("lumis", &read("packages/solarized.json")),
    ///     Err(ListingError::HashMismatch { .. })
    /// ));
    /// # Ok::<(), ListingError>(())
    /// ```
    pub fn read_listing(&self, id: &str, bytes: &[u8]) -> Result<VerifiedListing, ListingError> {
        let entry = self
            .entry(id)
            .ok_or_else(|| ListingError::NotInIndex(id.to_string()))?;
        let actual = sha256_hex(bytes);
        if actual != entry.sha256 {
            return Err(ListingError::HashMismatch {
                id: id.to_string(),
                expected: entry.sha256.clone(),
                actual,
            });
        }
        let listing = Listing::parse_unverified(bytes)?;
        if listing.id() != id {
            return Err(ListingError::IdMismatch {
                filed: id.to_string(),
                found: listing.id().to_string(),
            });
        }
        Ok(VerifiedListing {
            listing,
            index_serial: self.serial,
            index_sha256: self.sha256.clone(),
        })
    }
}
