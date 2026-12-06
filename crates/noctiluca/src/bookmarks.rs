//! Bookmarks, in a file of Noctiluca's own (decision 4):
//! `bookmarks.toml` in its data directory, written only when the user adds
//! or removes one. Each is a `[[bookmark]]` with a `url`, a `title` and an
//! optional `keyword`, which the address bar expands like a shortcut's.
//!
//! The format is a promise (the config guide): a file written by any 1.x
//! loads in every 1.x. An entry with no `url` is skipped; unknown keys are
//! ignored. The file is at most 4 MiB and 10,000 bookmarks are kept.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::Error;
use crate::clean::clean;

/// The most a `bookmarks.toml` may hold.
pub(crate) const MAX_FILE: u64 = 4 << 20;
/// The most bookmarks kept from one.
pub(crate) const MAX_BOOKMARKS: usize = 10_000;

/// A bookmark.
///
/// ```
/// use noctiluca::bookmarks::Bookmark;
///
/// let mark = Bookmark::new("https://docs.rs/{}", "docs.rs").keyword("d");
/// assert_eq!(mark.keyword.as_deref(), Some("d"));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Bookmark {
    /// Its address.
    pub url: String,
    /// Its title, cleaned.
    pub title: String,
    /// Typed in the address bar, it opens the bookmark; with `{}` in the
    /// address, the words after it fill it in.
    pub keyword: Option<String>,
}

impl Bookmark {
    /// A bookmark of `url`, titled `title`, with no keyword.
    pub fn new(url: impl Into<String>, title: impl Into<String>) -> Bookmark {
        Bookmark {
            url: url.into(),
            title: clean(&title.into()),
            keyword: None,
        }
    }

    /// Its keyword.
    #[must_use]
    pub fn keyword(mut self, keyword: impl Into<String>) -> Bookmark {
        self.keyword = Some(keyword.into());
        self
    }
}

/// The bookmarks file: `bookmarks.toml` ([`Bookmarks::load`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmarks {
    #[doc(hidden)]
    pub path: Option<PathBuf>,
    #[doc(hidden)]
    pub items: Vec<Bookmark>,
}

/// `path`'s text, or `None` when it holds more than `max` bytes.
pub(crate) fn read_capped(path: &Path, max: u64) -> io::Result<Option<String>> {
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(max + 1)
        .read_to_string(&mut text)?;
    Ok((text.len() as u64 <= max).then_some(text))
}

/// The bookmarks file's usual place.
#[doc(hidden)]
pub fn default_path() -> Option<PathBuf> {
    crate::config::data_dir().map(|d| d.join("bookmarks.toml"))
}

impl Bookmarks {
    /// Read `path`; a missing file is no bookmarks.
    ///
    /// # Errors
    ///
    /// [`Error::Config`] for a file that is not TOML or is over 4 MiB;
    /// [`Error::Io`] when it cannot be read.
    pub fn load(path: &Path) -> Result<Bookmarks, Error> {
        let text = match read_capped(path, MAX_FILE) {
            Ok(Some(text)) => text,
            Ok(None) => {
                return Err(Error::config(
                    Some(path.to_path_buf()),
                    format!("larger than {} MiB", MAX_FILE >> 20),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(Error::Io(e)),
        };
        Bookmarks::parse(&text, Some(path))
    }

    /// The bookmarks in `text`, from the file at `path`.
    #[doc(hidden)]
    pub fn parse(text: &str, path: Option<&Path>) -> Result<Bookmarks, Error> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| Error::toml(path.map(Path::to_path_buf), text, &e))?;
        let items = table
            .get("bookmark")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|b| {
                let b = b.as_table()?;
                Some(Bookmark {
                    url: b.get("url")?.as_str()?.to_string(),
                    title: clean(b.get("title").and_then(|t| t.as_str()).unwrap_or_default()),
                    keyword: b
                        .get("keyword")
                        .and_then(|k| k.as_str())
                        .map(str::to_string),
                })
            })
            .take(MAX_BOOKMARKS)
            .collect();
        Ok(Bookmarks {
            path: path.map(Path::to_path_buf),
            items,
        })
    }

    /// The bookmarks, in the file's order.
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }

    /// The file they were read from, which [`add`](Self::add) and
    /// [`remove`](Self::remove) write.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Add `bookmark` (replacing one with its address) and save.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn add(&mut self, bookmark: Bookmark) -> io::Result<()> {
        self.items.retain(|b| b.url != bookmark.url);
        self.items.push(bookmark);
        self.save()
    }

    /// Remove the bookmark of `url` and save; whether there was one.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn remove(&mut self, url: &str) -> io::Result<bool> {
        let before = self.items.len();
        self.items.retain(|b| b.url != url);
        self.save()?;
        Ok(self.items.len() != before)
    }

    /// Whether `url` is bookmarked.
    pub fn contains(&self, url: &str) -> bool {
        self.items.iter().any(|b| b.url == url)
    }

    fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut doc = toml_edit::DocumentMut::new();
        let mut all = toml_edit::ArrayOfTables::new();
        for b in &self.items {
            let mut t = toml_edit::Table::new();
            t.insert("url", toml_edit::value(b.url.as_str()));
            t.insert("title", toml_edit::value(b.title.as_str()));
            if let Some(k) = &b.keyword {
                t.insert("keyword", toml_edit::value(k.as_str()));
            }
            all.push(t);
        }
        doc.insert("bookmark", toml_edit::Item::ArrayOfTables(all));
        rich_intuituive::write_atomic(path, doc.to_string().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_round_trip_with_keywords() {
        let path =
            std::env::temp_dir().join(format!("noctiluca-marks-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut marks = Bookmarks::load(&path).unwrap();
        assert!(marks.items.is_empty());
        marks
            .add(Bookmark {
                url: "https://docs.rs/serde".into(),
                title: "serde".into(),
                keyword: Some("sd".into()),
            })
            .unwrap();
        let again = Bookmarks::load(&path).unwrap();
        assert_eq!(again.items, marks.items);
        let config = crate::config::Config::default();
        assert_eq!(
            config.destination("sd", "about:blank", &again.items).url(),
            "https://docs.rs/serde"
        );
        assert!(marks.remove("https://docs.rs/serde").unwrap());
        assert!(Bookmarks::load(&path).unwrap().items.is_empty());
        std::fs::remove_file(&path).ok();
    }
}
