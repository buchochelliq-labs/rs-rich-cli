//! Choosing a version for the running host
//! ([design: Resolving a version](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/marketplace.md#resolving-a-version)).

use semver::Version;

use crate::error::{Incompatibility, ResolveError};
use crate::index::{VerifiedListing, VerifiedVersion};
use crate::listing::{CRATE_CAPABILITIES, Kind, ListedVersion, PERMISSIONS, Requires};

/// `rich_micro::package::SCHEMA_VERSION`, the newest `pack.json` schema
/// the host reads. Restated here so this crate does not build rs-rich-micro
/// (and its image decoders); rs-rich-cli's tests check that the two agree.
pub const MICRO_SCHEMA_VERSION: u64 = 1;

/// `rich_micro::package::SCHEMA_VERSIONS`, every `pack.json` schema the
/// host reads: a micro pack listing whose `micro_schema` is in it is
/// compatible. Restated as [`MICRO_SCHEMA_VERSION`] is.
pub const MICRO_SCHEMA_VERSIONS: std::ops::RangeInclusive<u64> = 1..=1;

/// The theme format the host reads: `1`, upstream `rich`'s `[styles]` INI
/// file, as `--theme-file` reads it.
pub const THEME_FORMAT: u64 = 1;

/// The Agent Client Protocol version the workspace's ACP client
/// (rs-rich-acp, Cornacai's) speaks: an agent listing that needs another
/// is not offered.
pub const ACP_VERSION: u64 = 1;

/// What the running host loads, as the host says: this crate names none of
/// the host's own crates, so a host builds its `Host` from its own
/// constants ([`Host::new`]). A test sets a field to play a host of another
/// version.
///
/// # Security
///
/// A `Host` decides which versions count as loadable (resolution), not
/// what is trusted: a wrong one can pick a version the host then fails to
/// load, never bytes the index does not pin.
///
/// ```
/// use rich_marketplace::Host;
/// use rich_marketplace::semver::Version;
///
/// // rs-rich-plugin-api 0.1.0, runtime ABI 1.0, and the WASM capability
/// // kinds that ABI knows.
/// let host = Host::new(
///     Version::new(0, 1, 0),
///     (1, 0),
///     ["transform", "highlighter", "fence-markup", "fence-ansi"],
/// );
/// assert_eq!(host.abi_major, 1);
/// let older = host.clone().abi_major(0);
/// assert_eq!(older.abi_major, 0);
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Host {
    /// The version of the rs-rich-plugin-api crate the host is built
    /// with: a crate listing's `requires.plugin_api` is a requirement on it.
    pub plugin_api: Version,
    /// The runtime ABI major the host loads (rs-rich-plugin-api's
    /// `abi::ABI_MAJOR`): a WASM plugin of any minor of it loads.
    pub abi_major: u32,
    /// The runtime ABI minor the host has (`abi::ABI_MINOR`).
    pub abi_minor: u32,
    /// The WASM capability kinds the host knows (`abi::CapabilityKind`'s
    /// names): a version declaring another needs a newer host.
    pub wasm_capability_kinds: Vec<String>,
    /// The newest micro pack schema the host reads; [`MICRO_SCHEMA_VERSION`]
    /// by default. A listing requiring exactly this one is compatible
    /// whatever [`micro_schemas`](Self::micro_schemas) says.
    pub micro_schema: u64,
    /// Every micro pack schema the host reads; [`MICRO_SCHEMA_VERSIONS`] by
    /// default. A listing whose `micro_schema` is in it is compatible.
    pub micro_schemas: std::ops::RangeInclusive<u64>,
    /// The theme format the host reads; [`THEME_FORMAT`] by default.
    pub theme_format: u64,
    /// The ACP version the host's client speaks; [`ACP_VERSION`] by default.
    pub acp: u64,
}

impl Host {
    /// A host built with rs-rich-plugin-api `plugin_api`, loading runtime
    /// ABI `abi` (`(major, minor)`) and knowing `wasm_capability_kinds`;
    /// the micro, theme and ACP versions are this crate's constants.
    pub fn new<S: Into<String>>(
        plugin_api: Version,
        abi: (u32, u32),
        wasm_capability_kinds: impl IntoIterator<Item = S>,
    ) -> Self {
        Host {
            plugin_api,
            abi_major: abi.0,
            abi_minor: abi.1,
            wasm_capability_kinds: wasm_capability_kinds.into_iter().map(Into::into).collect(),
            micro_schema: MICRO_SCHEMA_VERSION,
            micro_schemas: MICRO_SCHEMA_VERSIONS,
            theme_format: THEME_FORMAT,
            acp: ACP_VERSION,
        }
    }

    /// The same host with rs-rich-plugin-api at `version`.
    #[must_use]
    pub fn plugin_api(mut self, version: Version) -> Self {
        self.plugin_api = version;
        self
    }

    /// The same host loading ABI major `major`.
    #[must_use]
    pub fn abi_major(mut self, major: u32) -> Self {
        self.abi_major = major;
        self
    }

    /// The same host at ABI minor `minor`.
    #[must_use]
    pub fn abi_minor(mut self, minor: u32) -> Self {
        self.abi_minor = minor;
        self
    }

    /// The same host knowing these WASM capability kinds.
    #[must_use]
    pub fn wasm_capability_kinds<S: Into<String>>(
        mut self,
        kinds: impl IntoIterator<Item = S>,
    ) -> Self {
        self.wasm_capability_kinds = kinds.into_iter().map(Into::into).collect();
        self
    }

    /// The same host reading micro pack schema `version` and no other.
    #[must_use]
    pub fn micro_schema(mut self, version: u64) -> Self {
        self.micro_schema = version;
        self.micro_schemas = version..=version;
        self
    }

    /// The same host reading the micro pack schemas `versions`, the newest
    /// of them as [`micro_schema`](Self::micro_schema).
    ///
    /// ```
    /// use rich_marketplace::Host;
    /// use rich_marketplace::semver::Version;
    ///
    /// let host = Host::new(Version::new(0, 1, 0), (1, 0), ["transform"]).micro_schemas(1..=2);
    /// assert_eq!(host.micro_schema, 2);
    /// ```
    #[must_use]
    pub fn micro_schemas(mut self, versions: std::ops::RangeInclusive<u64>) -> Self {
        self.micro_schema = *versions.end();
        self.micro_schemas = versions;
        self
    }

    /// The same host reading theme format `version`.
    #[must_use]
    pub fn theme_format(mut self, version: u64) -> Self {
        self.theme_format = version;
        self
    }

    /// The same host speaking ACP `version`.
    #[must_use]
    pub fn acp(mut self, version: u64) -> Self {
        self.acp = version;
        self
    }

    /// Whether this host can use `version` of a package of `kind`: the
    /// loaders' rules (a WASM plugin of the host's ABI major, a crate whose
    /// plugin API requirement the host's rs-rich-plugin-api meets), and
    /// that every capability kind and permission is one the host knows
    /// (a WASM plugin's against [`Host::wasm_capability_kinds`], the
    /// others against this release's).
    pub fn check(&self, kind: Kind, version: &ListedVersion) -> Result<(), Incompatibility> {
        // What a newer release added, which this one cannot judge.
        if let Some(unknown) = version
            .permissions
            .iter()
            .find(|p| !PERMISSIONS.contains(&p.as_str()))
        {
            return Err(Incompatibility::UnknownPermission {
                permission: unknown.clone(),
            });
        }
        if kind == Kind::Crate
            && let Some(unknown) = version
                .capabilities
                .iter()
                .find(|c| !CRATE_CAPABILITIES.contains(&c.kind.as_str()))
        {
            return Err(Incompatibility::UnknownCapability {
                kind: unknown.kind.clone(),
            });
        }
        match &version.requires {
            Requires::Abi { major, minor } => {
                // Any minor of the host's major, as the loader decides: what
                // a newer minor adds is checked where it appears.
                if *major != self.abi_major {
                    return Err(Incompatibility::Abi {
                        required: (*major, *minor),
                        host: (self.abi_major, self.abi_minor),
                    });
                }
                if kind == Kind::WasmPlugin
                    && let Some(unknown) = version
                        .capabilities
                        .iter()
                        .find(|c| !self.wasm_capability_kinds.contains(&c.kind))
                {
                    return Err(Incompatibility::UnknownCapability {
                        kind: unknown.kind.clone(),
                    });
                }
            }
            Requires::PluginApi(required) => {
                if !required.matches(&self.plugin_api) {
                    return Err(Incompatibility::PluginApi {
                        required: required.clone(),
                        host: self.plugin_api.clone(),
                    });
                }
            }
            Requires::MicroSchema(required)
                if *required != self.micro_schema && !self.micro_schemas.contains(required) =>
            {
                return Err(Incompatibility::MicroSchema {
                    required: *required,
                    host: self.micro_schema,
                });
            }
            Requires::ThemeFormat(required) if *required != self.theme_format => {
                return Err(Incompatibility::ThemeFormat {
                    required: *required,
                    host: self.theme_format,
                });
            }
            Requires::Acp(required) if *required != self.acp => {
                return Err(Incompatibility::Acp {
                    required: *required,
                    host: self.acp,
                });
            }
            _ => {}
        }
        Ok(())
    }
}

/// Which version to resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Request {
    /// The newest candidate: not yanked, not a pre-release, and loadable.
    Newest,
    /// Exactly this version (the only way to get a pre-release). A yanked
    /// or unloadable one is refused.
    Exact(semver::Version),
}

/// Choose the version of `listing` to install on `host`.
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
/// use rich_marketplace::semver::Version;
/// use rich_marketplace::{resolve, Host, Incompatibility, Request, ResolveError};
///
/// let listing = index.read_listing("lumis", &read("packages/lumis.json")).unwrap();
/// // lumis 0.1.0 needs rs-rich-plugin-api ^0.1.0.
/// let host = Host::new(Version::new(0, 1, 0), (1, 0), ["transform"]);
/// let version = resolve(&listing, &host, &Request::Newest)?;
/// assert_eq!(version.version(), &Version::new(0, 1, 0));
///
/// // A host built with rs-rich-plugin-api 0.0.x has no candidate, and is
/// // told a newer host would have one.
/// let older = host.plugin_api(Version::new(0, 0, 9));
/// assert!(matches!(
///     resolve(&listing, &older, &Request::Newest),
///     Err(ResolveError::NoCandidate { newer_host_needed: Some(_), .. })
/// ));
/// # Ok::<(), ResolveError>(())
/// ```
pub fn resolve<'a>(
    listing: &'a VerifiedListing,
    host: &Host,
    request: &Request,
) -> Result<VerifiedVersion<'a>, ResolveError> {
    match request {
        Request::Exact(wanted) => {
            let version = listing
                .version(wanted)
                .ok_or_else(|| ResolveError::NoSuchVersion {
                    id: listing.id.clone(),
                    version: wanted.to_string(),
                })?;
            if let Some(reason) = &version.yanked {
                return Err(ResolveError::Yanked {
                    id: listing.id.clone(),
                    version: version.version.to_string(),
                    reason: reason.clone(),
                });
            }
            host.check(listing.kind, &version)
                .map_err(|reason| ResolveError::Incompatible {
                    id: listing.id.clone(),
                    version: version.version.to_string(),
                    reason,
                })?;
            Ok(version)
        }
        Request::Newest => {
            let mut newer_host_needed = None;
            for version in &listing.versions {
                if version.is_yanked() || !version.version.pre.is_empty() {
                    continue;
                }
                match host.check(listing.kind, version) {
                    Ok(()) => return Ok(VerifiedVersion::new(listing, version)),
                    Err(reason) if reason.needs_newer_host() && newer_host_needed.is_none() => {
                        newer_host_needed = Some(version.version.to_string());
                    }
                    Err(_) => {}
                }
            }
            Err(ResolveError::NoCandidate {
                id: listing.id.clone(),
                newer_host_needed,
            })
        }
    }
}
