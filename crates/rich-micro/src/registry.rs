//! The layered registry (#567, #583).
//!
//! The public documentation is in the crate docs, [Registry](crate#registry).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rich_ext::cli_doc::{Explanation, Layer as PrecedenceLayer, Precedence};

use crate::error::{LimitKind, ManifestProblem, MicroError};
use crate::limits::PackageLimits;
use crate::model::{Layer, MicroAsset, Origin};
use crate::name::check_name;
use crate::package::{self, Loaded};

/// Where each file-backed layer lives. Build one with
/// [`MicroRoots::from_env`], or with its setters for tests and embedders.
///
/// ```
/// use rich_micro::{MicroRegistry, MicroRoots, PackageLimits};
///
/// let dir = std::env::temp_dir().join("rich-micro-doc-roots");
/// let roots = MicroRoots::default()
///     .builtin_set(true)
///     .project(Some(MicroRoots::project_dir(&dir)))
///     .project_trusted(false);
/// let (registry, report) = MicroRegistry::load(&roots, &PackageLimits::default());
/// assert!(registry.resolve("status/success").is_some());
/// assert!(report.rejected.is_empty());
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MicroRoots {
    /// Load the library's own built-in set ([`crate::builtin`]), compiled
    /// in. On in [`from_env`](Self::from_env); off in `default()`.
    pub builtin_set: bool,
    /// Built-in packages shipped on disk, if any, loaded after the
    /// library's own set: for distributions that ship more.
    pub builtin: Option<PathBuf>,
    /// The user's directory, normally `~/.config/rich/micro/`.
    pub user: Option<PathBuf>,
    /// The project's directory, normally `<project>/.rich/micro/`.
    pub project: Option<PathBuf>,
    /// Whether to load [`project`](Self::project). Off unless the caller
    /// decided the project is trusted.
    pub project_trusted: bool,
    /// Packs installed for the user (each a pack archive or directory),
    /// loaded into the user layer after [`user`](Self::user), so the
    /// user's own assets keep their names. A host fills it from the
    /// marketplace's install directory (rs-rich-marketplace's
    /// `InstallDir::micro_packs`), so packs installed with
    /// `rich plugin install` load wherever micro assets do. Empty in
    /// `default()` and [`from_env`](Self::from_env): this crate does not
    /// read the marketplace's files itself.
    pub packs: Vec<PathBuf>,
}

impl MicroRoots {
    /// The user layer as `rich`'s CLI finds it ([`user_dir_from_env`](Self::user_dir_from_env)),
    /// and the project layer under `project_root`, **untrusted**: call
    /// [`project_trusted`](Self::project_trusted) to load it.
    pub fn from_env(project_root: Option<&Path>) -> Self {
        MicroRoots {
            builtin_set: true,
            builtin: None,
            user: Self::user_dir_from_env(),
            project: project_root.map(Self::project_dir),
            project_trusted: false,
            packs: Vec::new(),
        }
    }

    /// `<home>/.config/rich/micro`: the user layer where `XDG_CONFIG_HOME`
    /// does not say otherwise.
    pub fn user_dir(home: &Path) -> PathBuf {
        home.join(".config").join("rich").join("micro")
    }

    /// The user layer as `rich`'s CLI finds it, beside its config file:
    /// `$XDG_CONFIG_HOME/rich/micro` when `XDG_CONFIG_HOME` is an absolute
    /// path (a relative one is ignored), else `<home>/.config/rich/micro`
    /// (`HOME`, else `USERPROFILE`). `None` when neither is set.
    ///
    /// While `$XDG_CONFIG_HOME/rich` does not exist and `<home>/.config/rich`
    /// holds files, the old directory is used: the `rich` CLI moves to the
    /// new one with a one-time notice, creating it.
    pub fn user_dir_from_env() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        user_dir_from(
            home.as_deref(),
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        )
    }

    /// `<project>/.rich/micro`.
    pub fn project_dir(project_root: &Path) -> PathBuf {
        project_root.join(".rich").join("micro")
    }

    /// Set the `builtin_set` field.
    #[must_use]
    pub fn builtin_set(mut self, builtin_set: bool) -> Self {
        self.builtin_set = builtin_set;
        self
    }

    /// Set the `builtin` field.
    #[must_use]
    pub fn builtin(mut self, builtin: Option<PathBuf>) -> Self {
        self.builtin = builtin;
        self
    }

    /// Set the `user` field.
    #[must_use]
    pub fn user(mut self, user: Option<PathBuf>) -> Self {
        self.user = user;
        self
    }

    /// Set the `project` field.
    #[must_use]
    pub fn project(mut self, project: Option<PathBuf>) -> Self {
        self.project = project;
        self
    }

    /// Set the `packs` field.
    #[must_use]
    pub fn packs(mut self, packs: Vec<PathBuf>) -> Self {
        self.packs = packs;
        self
    }

    /// Load the project layer (or not).
    #[must_use]
    pub fn project_trusted(mut self, trusted: bool) -> Self {
        self.project_trusted = trusted;
        self
    }
}

/// [`MicroRoots::user_dir_from_env`] from these values.
fn user_dir_from(
    home: Option<&Path>,
    xdg_config_home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let legacy = home.map(|home| home.join(".config").join("rich"));
    let xdg = xdg_config_home
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("rich"));
    let dir = match (xdg, legacy) {
        (Some(new), Some(old))
            if new != old
                && std::fs::symlink_metadata(&new).is_err()
                && std::fs::read_dir(&old).is_ok_and(|mut entries| entries.next().is_some()) =>
        {
            old
        }
        (Some(new), _) => new,
        (None, legacy) => legacy?,
    };
    Some(dir.join("micro"))
}

/// A package that could not be loaded, and why.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Rejected {
    /// The layer it was to load into.
    pub layer: Layer,
    /// Where it is.
    pub path: PathBuf,
    /// The package's path within its pack, for a package in a pack.
    pub package: Option<String>,
    /// Why it was rejected.
    pub error: MicroError,
}

impl std::fmt::Display for Rejected {
    /// `PATH (PACKAGE): ERROR`, with every control and format character in
    /// the path, the package entry and the error made visible; the fields
    /// keep the raw values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let package = self
            .package
            .as_deref()
            .map(|package| format!(" ({package})"))
            .unwrap_or_default();
        let text = format!("{}{package}: {}", self.path.display(), self.error);
        f.write_str(&crate::text::shown(&text))
    }
}

/// Two claims on one name within a layer. The first (in file-name order, or
/// the order of [`MicroRegistry::add`] calls) keeps it.
///
/// ```
/// use rich_micro::{Layer, MicroAsset, MicroRegistry};
///
/// let mut registry = MicroRegistry::new();
/// registry.add(Layer::Inline, MicroAsset::new("ok", "a check")?)?;
/// let collisions = registry.add(Layer::Inline, MicroAsset::new("ok", "a tick")?)?;
/// assert_eq!(collisions[0].name, "ok");
/// assert_eq!(collisions[0].kept.layer, Layer::Inline);
/// assert!(!collisions[0].via_alias);
/// # Ok::<(), rich_micro::MicroError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Collision {
    /// The layer both claims are in.
    pub layer: Layer,
    /// The name both claim.
    pub name: String,
    /// Where the asset that kept the name came from.
    pub kept: Origin,
    /// The asset that kept it: [`name`](Self::name), or the asset it is an
    /// alias of.
    pub kept_asset: String,
    /// Where the asset whose claim lost came from.
    pub dropped: Origin,
    /// The asset whose claim lost: [`name`](Self::name), or, when
    /// [`via_alias`](Self::via_alias), the asset whose alias it is.
    pub dropped_asset: String,
    /// Whether the losing claim is an alias (the asset itself loaded, under
    /// its own name).
    pub via_alias: bool,
}

impl std::fmt::Display for Collision {
    /// `NAME in the LAYER layer: kept KEPT from ORIGIN, ignored DROPPED from
    /// ORIGIN`, with every control and format character made visible.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let dropped = if self.via_alias {
            format!(
                "alias {} of {} from {}",
                self.name, self.dropped_asset, self.dropped
            )
        } else {
            format!("{} from {}", self.dropped_asset, self.dropped)
        };
        let text = format!(
            "{} in the {} layer: kept {} from {}, ignored {dropped}",
            self.name, self.layer, self.kept_asset, self.kept
        );
        f.write_str(&crate::text::shown(&text))
    }
}

/// Something a package or pack loaded with, but that its author should
/// see. The package loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LoadWarning {
    /// The layer it loaded into.
    pub layer: Layer,
    /// The package or pack.
    pub path: PathBuf,
    /// The asset it is about, for a package in a pack; `None` for the
    /// pack's own `pack.json`, or a package on its own.
    pub asset: Option<String>,
    /// What it is.
    pub kind: LoadWarningKind,
}

/// What a [`LoadWarning`] is about.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadWarningKind {
    /// Keys of a manifest or `pack.json` this release does not know, and
    /// ignored (a newer writer's optional keys, or a typo): as written
    /// (`fallback.KEY` inside `fallback`).
    IgnoredKeys(Vec<String>),
}

impl std::fmt::Display for LoadWarning {
    /// `PATH (ASSET): WHAT`, with every control and format character made
    /// visible (file names and keys are untrusted).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = self.path.display().to_string();
        let asset = self
            .asset
            .as_deref()
            .map(|asset| format!(" ({asset})"))
            .unwrap_or_default();
        let what = match &self.kind {
            LoadWarningKind::IgnoredKeys(keys) => {
                let keys: Vec<String> = keys.iter().map(|key| format!("{key:?}")).collect();
                format!(
                    "ignored keys this release does not read: {}",
                    keys.join(", ")
                )
            }
        };
        f.write_str(&crate::text::shown(&format!("{path}{asset}: {what}")))
    }
}

/// What loading reported. Loading never fails as a whole: a bad package is
/// rejected and the rest still load.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct LoadReport {
    /// The packages that could not be loaded.
    pub rejected: Vec<Rejected>,
    /// The names claimed twice within a layer.
    pub collisions: Vec<Collision>,
    /// Packages and packs that loaded with keys this release ignored.
    pub warnings: Vec<LoadWarning>,
    /// A project directory that exists but was not loaded, because the
    /// project is not trusted.
    pub untrusted_project: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
struct LayerAssets {
    /// Where the layer came from, for `explain`.
    origin: Option<String>,
    assets: BTreeMap<String, Arc<MicroAsset>>,
    /// alias -> asset name in this layer.
    aliases: BTreeMap<String, String>,
}

/// What one layer's loading has used of [`PackageLimits::max_layer_packages`] and
/// [`PackageLimits::max_layer_bytes`].
struct LayerLoad {
    entries: usize,
    bytes: std::rc::Rc<package::LayerBudget>,
}

impl LayerLoad {
    fn new(limits: &PackageLimits) -> Self {
        LayerLoad {
            entries: 0,
            bytes: package::LayerBudget::new(limits),
        }
    }
}

/// Assets by name, in layers. Cheap to clone (assets are shared).
///
/// ```
/// use rich_micro::{Layer, MicroAsset, MicroRegistry};
///
/// let mut registry = MicroRegistry::new();
/// registry.add(Layer::User, MicroAsset::new("ok", "check mark")?.with_text("ok")?)?;
/// registry.add(Layer::Inline, MicroAsset::new("ok", "tick")?.with_text("v")?)?;
/// let asset = registry.resolve("ok").unwrap();
/// assert_eq!(asset.alt(), "tick");
/// assert_eq!(asset.origin().layer, Layer::Inline);
/// # Ok::<(), rich_micro::MicroError>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct MicroRegistry {
    layers: [LayerAssets; 4],
}

impl MicroRegistry {
    /// An empty registry: every layer present, none holding anything.
    /// [`builtin`](Self::builtin) has the library's built-in set.
    pub fn new() -> Self {
        let mut registry = MicroRegistry::default();
        registry.layers[Layer::BuiltIn.index()].origin = Some("rs-rich-micro".to_string());
        registry.layers[Layer::Inline.index()].origin = Some("code".to_string());
        registry
    }

    /// A registry holding the library's built-in set ([`crate::builtin`])
    /// in its built-in layer.
    ///
    /// ```
    /// use rich_micro::MicroRegistry;
    ///
    /// let registry = MicroRegistry::builtin();
    /// let loading = registry.require("status/loading")?;
    /// assert_eq!(loading.license(), Some("MIT"));
    /// # Ok::<(), rich_micro::MicroError>(())
    /// ```
    pub fn builtin() -> Self {
        let mut registry = MicroRegistry::new();
        registry.load_builtin_set(&mut LoadReport::default());
        registry
    }

    /// Add the library's built-in set to the built-in layer.
    pub fn load_builtin_set(&mut self, report: &mut LoadReport) {
        for (pack, loaded) in crate::builtin::PACKS
            .iter()
            .zip(crate::builtin::packs(Layer::BuiltIn))
        {
            let path = PathBuf::from(format!("builtin:{pack}"));
            match loaded {
                Ok(pack) => self.add_loaded(Layer::BuiltIn, &path, Loaded::Pack(pack), report),
                Err(error) => report.rejected.push(Rejected {
                    layer: Layer::BuiltIn,
                    path,
                    package: None,
                    error,
                }),
            }
        }
    }

    /// Load every file-backed layer in `roots`, and the built-in set when
    /// `roots.builtin_set`. The project layer loads only when
    /// `roots.project_trusted`. The installed packs (`roots.packs`) load
    /// into the user layer after its directory, within the same layer
    /// limits.
    pub fn load(roots: &MicroRoots, limits: &PackageLimits) -> (Self, LoadReport) {
        let mut registry = MicroRegistry::new();
        let mut report = LoadReport::default();
        if roots.builtin_set {
            registry.load_builtin_set(&mut report);
        }
        if let Some(dir) = &roots.builtin {
            registry.load_dir(Layer::BuiltIn, dir, limits, &mut report);
        }
        let mut user = LayerLoad::new(limits);
        if let Some(dir) = &roots.user {
            registry.load_dir_in(Layer::User, dir, limits, &mut report, &mut user);
        }
        for path in &roots.packs {
            if user.entries >= limits.max_layer_packages {
                report.rejected.push(Rejected {
                    layer: Layer::User,
                    path: path.clone(),
                    package: None,
                    error: MicroError::limit(
                        path.display(),
                        LimitKind::LayerPackages,
                        None,
                        limits.max_layer_packages as u64,
                    ),
                });
                continue;
            }
            user.entries += 1;
            match package::load_in(path, Layer::User, limits, &user.bytes) {
                Ok(loaded @ Loaded::Pack(_)) => {
                    registry.add_loaded(Layer::User, path, loaded, &mut report)
                }
                Ok(Loaded::Package(_)) => report.rejected.push(Rejected {
                    layer: Layer::User,
                    path: path.clone(),
                    package: None,
                    error: MicroError::manifest(path.display(), ManifestProblem::NotAPack),
                }),
                Err(error) => report.rejected.push(Rejected {
                    layer: Layer::User,
                    path: path.clone(),
                    package: None,
                    error,
                }),
            }
        }
        if let Some(dir) = &roots.project {
            if roots.project_trusted {
                registry.load_dir(Layer::Project, dir, limits, &mut report);
            } else if dir.is_dir() {
                report.untrusted_project = Some(dir.clone());
            }
        }
        (registry, report)
    }

    /// Load every package and pack in `dir` into `layer`, in file-name order.
    /// Entries are package or pack directories and `.richmicro` / `.zip`
    /// archives; hidden entries and other files are skipped. An entry named
    /// like an archive that is not a regular file (a FIFO, socket or device)
    /// is rejected without being opened. A missing directory is an empty
    /// layer.
    ///
    /// At most [`PackageLimits::max_layer_packages`] entries are read, in that
    /// order, and they may read [`PackageLimits::max_layer_bytes`] in all; the rest
    /// are reported as one rejection.
    pub fn load_dir(
        &mut self,
        layer: Layer,
        dir: &Path,
        limits: &PackageLimits,
        report: &mut LoadReport,
    ) {
        let mut budget = LayerLoad::new(limits);
        self.load_dir_in(layer, dir, limits, report, &mut budget);
    }

    fn load_dir_in(
        &mut self,
        layer: Layer,
        dir: &Path,
        limits: &PackageLimits,
        report: &mut LoadReport,
        budget: &mut LayerLoad,
    ) {
        if layer != Layer::BuiltIn || self.layers[layer.index()].assets.is_empty() {
            self.layers[layer.index()].origin = Some(dir.display().to_string());
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                report.rejected.push(Rejected {
                    layer,
                    path: dir.to_path_buf(),
                    package: None,
                    error: MicroError::io(dir.display(), error),
                });
                return;
            }
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.starts_with('.') || name.is_empty() {
                    return false;
                }
                path.is_dir()
                    || path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e == "richmicro" || e == "zip")
            })
            .collect();
        paths.sort();
        let left = limits.max_layer_packages.saturating_sub(budget.entries);
        if paths.len() > left {
            report.rejected.push(Rejected {
                layer,
                path: dir.to_path_buf(),
                package: None,
                error: MicroError::limit(
                    dir.display(),
                    LimitKind::LayerPackages,
                    Some(paths.len() as u64 + budget.entries as u64),
                    limits.max_layer_packages as u64,
                ),
            });
            paths.truncate(left);
        }
        budget.entries += paths.len();
        for path in paths {
            match package::load_in(&path, layer, limits, &budget.bytes) {
                Ok(loaded) => self.add_loaded(layer, &path, loaded, report),
                Err(error) => report.rejected.push(Rejected {
                    layer,
                    path,
                    package: None,
                    error,
                }),
            }
        }
    }

    /// Add a loaded package or pack at `path` to `layer`, reporting what it
    /// rejected, ignored or lost to an earlier claim.
    fn add_loaded(&mut self, layer: Layer, path: &Path, loaded: Loaded, report: &mut LoadReport) {
        match loaded {
            Loaded::Package(asset) => {
                if !asset.ignored_keys().is_empty() {
                    report.warnings.push(LoadWarning {
                        layer,
                        path: path.to_path_buf(),
                        asset: None,
                        kind: LoadWarningKind::IgnoredKeys(asset.ignored_keys().to_vec()),
                    });
                }
                report.collisions.extend(self.insert(layer, *asset));
            }
            Loaded::Pack(pack) => {
                if !pack.ignored_keys.is_empty() {
                    report.warnings.push(LoadWarning {
                        layer,
                        path: path.to_path_buf(),
                        asset: None,
                        kind: LoadWarningKind::IgnoredKeys(pack.ignored_keys),
                    });
                }
                for asset in pack.assets {
                    if !asset.ignored_keys().is_empty() {
                        report.warnings.push(LoadWarning {
                            layer,
                            path: path.to_path_buf(),
                            asset: Some(asset.name().to_string()),
                            kind: LoadWarningKind::IgnoredKeys(asset.ignored_keys().to_vec()),
                        });
                    }
                    report.collisions.extend(self.insert(layer, asset));
                }
                for rejected in pack.rejected {
                    report.rejected.push(Rejected {
                        layer,
                        path: path.to_path_buf(),
                        package: Some(rejected.path),
                        error: rejected.error,
                    });
                }
            }
        }
    }

    /// Add `asset` to `layer` (its origin's layer is set to it). The first
    /// claim on a name in a layer keeps it: a later one is dropped and
    /// returned as a [`Collision`], and so is an alias that clashes.
    pub fn add(&mut self, layer: Layer, asset: MicroAsset) -> Result<Vec<Collision>, MicroError> {
        asset.validate()?;
        Ok(self.insert(layer, asset))
    }

    fn insert(&mut self, layer: Layer, asset: MicroAsset) -> Vec<Collision> {
        let origin = Origin {
            layer,
            ..asset.origin().clone()
        };
        let asset = asset.with_origin(origin);
        let slot = &mut self.layers[layer.index()];
        let mut collisions = Vec::new();
        let name = asset.name().to_string();
        let existing = slot.assets.get(&name).cloned().or_else(|| {
            slot.aliases
                .get(&name)
                .and_then(|target| slot.assets.get(target).cloned())
        });
        if let Some(existing) = existing {
            collisions.push(Collision {
                layer,
                name: name.clone(),
                kept: existing.origin().clone(),
                kept_asset: existing.name().to_string(),
                dropped: asset.origin().clone(),
                dropped_asset: name.clone(),
                via_alias: false,
            });
            return collisions;
        }
        for alias in asset.aliases() {
            let taken = slot
                .assets
                .get(alias)
                .or_else(|| slot.aliases.get(alias).and_then(|t| slot.assets.get(t)))
                .cloned();
            match taken {
                Some(existing) => collisions.push(Collision {
                    layer,
                    name: alias.clone(),
                    kept: existing.origin().clone(),
                    kept_asset: existing.name().to_string(),
                    dropped: asset.origin().clone(),
                    dropped_asset: name.clone(),
                    via_alias: true,
                }),
                None => {
                    slot.aliases.insert(alias.clone(), name.clone());
                }
            }
        }
        slot.assets.insert(name, Arc::new(asset));
        collisions
    }

    /// Remove `name` (not an alias) from `layer`, with its aliases.
    pub fn remove(&mut self, layer: Layer, name: &str) -> Option<Arc<MicroAsset>> {
        let slot = &mut self.layers[layer.index()];
        let removed = slot.assets.remove(name)?;
        slot.aliases.retain(|_, target| target != name);
        Some(removed)
    }

    /// The asset `name` (or an alias) means in `layer` alone.
    pub fn get(&self, layer: Layer, name: &str) -> Option<&Arc<MicroAsset>> {
        let slot = &self.layers[layer.index()];
        slot.assets.get(name).or_else(|| {
            slot.aliases
                .get(name)
                .and_then(|target| slot.assets.get(target))
        })
    }

    /// The asset `name` resolves to: the highest layer that has it.
    pub fn resolve(&self, name: &str) -> Option<&Arc<MicroAsset>> {
        Layer::ALL
            .iter()
            .rev()
            .find_map(|layer| self.get(*layer, name))
    }

    /// [`resolve`](Self::resolve), with an error that names the asset.
    pub fn require(&self, name: &str) -> Result<&Arc<MicroAsset>, MicroError> {
        check_name(name)?;
        self.resolve(name)
            .ok_or_else(|| MicroError::UnknownAsset(name.to_string()))
    }

    /// Every lower layer's claim on `name` that the winner hides, highest
    /// first.
    pub fn shadowed(&self, name: &str) -> Vec<&Arc<MicroAsset>> {
        let mut claims = Layer::ALL
            .iter()
            .rev()
            .filter_map(|layer| self.get(*layer, name));
        claims.next();
        claims.collect()
    }

    /// Every effective asset name (not aliases), sorted.
    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .layers
            .iter()
            .flat_map(|slot| slot.assets.keys().map(String::as_str))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Every effective asset, by name.
    pub fn assets(&self) -> Vec<&Arc<MicroAsset>> {
        self.names()
            .into_iter()
            .filter_map(|name| self.resolve(name))
            .collect()
    }

    /// The assets in one layer, by name.
    pub fn layer(&self, layer: Layer) -> impl Iterator<Item = &Arc<MicroAsset>> {
        self.layers[layer.index()].assets.values()
    }

    /// Every layer as a [`Precedence`]: one key per name or alias, its value
    /// the asset it stands for and where that came from.
    pub fn precedence(&self) -> Precedence {
        let mut precedence = Precedence::new();
        for &layer in Layer::ALL {
            let slot = &self.layers[layer.index()];
            let mut entry = PrecedenceLayer::new(layer.as_str());
            if let Some(origin) = &slot.origin {
                // A layer directory's path is the filesystem's, and may hold
                // terminal controls: shown, never run.
                entry = entry.origin(rich_ext::sanitize::sanitize_terminal_controls(origin));
            }
            let mut values: BTreeMap<&str, String> = BTreeMap::new();
            for (name, asset) in &slot.assets {
                values.insert(name, describe(asset));
            }
            for (alias, target) in &slot.aliases {
                values.insert(alias, format!("alias of {target}"));
            }
            for (key, value) in values {
                entry = entry.value(key, value);
            }
            precedence = precedence.layer(entry);
        }
        precedence
    }

    /// How `name` resolved: the winning layer first, then what it overrides.
    /// A renderable; `None` when no layer has the name.
    pub fn explain(&self, name: &str) -> Option<Explanation> {
        self.precedence().explain(name)
    }
}

fn describe(asset: &MicroAsset) -> String {
    let mut out = format!("{} {}", asset.name(), asset.size());
    if let Some(version) = asset.version() {
        out.push_str(&format!(" v{version}"));
    }
    if let Some(pack) = &asset.origin().pack {
        out.push_str(&format!(" (pack {pack})"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_layer_follows_an_absolute_xdg_config_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let xdg = dir.path().join("xdg");
        std::fs::create_dir_all(&home).unwrap();
        let old = home.join(".config/rich/micro");
        // No XDG_CONFIG_HOME, or a relative one: the old place.
        assert_eq!(user_dir_from(Some(&home), None), Some(old.clone()));
        assert_eq!(
            user_dir_from(Some(&home), Some("relative".as_ref())),
            Some(old.clone())
        );
        // An absolute one, nothing to move: the new place.
        assert_eq!(
            user_dir_from(Some(&home), Some(xdg.as_os_str())),
            Some(xdg.join("rich/micro"))
        );
        // The old directory holds files and the new one does not exist yet:
        // the old one, until the CLI makes the new one.
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(
            user_dir_from(Some(&home), Some(xdg.as_os_str())),
            Some(old.clone())
        );
        std::fs::create_dir_all(xdg.join("rich")).unwrap();
        assert_eq!(
            user_dir_from(Some(&home), Some(xdg.as_os_str())),
            Some(xdg.join("rich/micro"))
        );
        // No home: only XDG_CONFIG_HOME.
        assert_eq!(
            user_dir_from(None, Some(xdg.as_os_str())),
            Some(xdg.join("rich/micro"))
        );
        assert_eq!(user_dir_from(None, None), None);
    }
}
