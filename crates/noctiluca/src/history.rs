//! What is kept between sessions beside the bookmarks: the pages visited
//! (the history, searched from its list) and the tabs that were open (the
//! session, restored on start).
//!
//! Both are small text files in the data directory, one record a line,
//! fields separated by tabs. A file that cannot be read, or a line that
//! does not parse, is skipped: neither file is worth an error at start.
//!
//! A tab here is an address, a title and a place in the strip. One page
//! is live at a time: going to another tab opens its address again, so a
//! tab in the background does not run, play or keep a form's text.

use std::io;
use std::path::{Path, PathBuf};

/// The most visits kept: the oldest go first.
const MAX_VISITS: usize = 5000;

/// The most closed tabs kept to reopen.
const MAX_CLOSED: usize = 25;

/// The most tabs a session file restores.
const MAX_TABS: usize = 200;

/// The largest file read, and so written.
const MAX_FILE: u64 = 8 << 20;

/// One page visited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    /// Its address.
    pub url: String,
    /// Its title when it was left (empty: none).
    pub title: String,
    /// When, in seconds since the Unix epoch.
    pub at: u64,
}

/// The pages visited, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    items: Vec<Visit>,
    path: Option<PathBuf>,
}

/// The history file's usual place: `history.tsv` in the data directory.
pub fn default_path() -> Option<PathBuf> {
    crate::config::data_dir().map(|d| d.join("history.tsv"))
}

/// The session file's usual place: `session.tsv` in the data directory.
pub fn session_path() -> Option<PathBuf> {
    crate::config::data_dir().map(|d| d.join("session.tsv"))
}

/// One field of a record: no tab and no line break in it.
fn field(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `path`'s text, when it is there and not over [`MAX_FILE`].
fn read(path: &Path) -> Option<String> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Whether `url` is a page worth keeping: not empty, not one of the
/// browser's own (`about:`), not a `data:` address.
fn kept(url: &str) -> bool {
    !url.is_empty() && !url.starts_with("about:") && !url.starts_with("data:")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Visit {
    /// How many bytes its line in the file takes.
    fn size(&self) -> u64 {
        (self.at.to_string().len() + self.url.len() + self.title.len() + 3) as u64
    }
}

impl History {
    /// The history kept in `path` (none yet when the file is missing),
    /// saved there on every visit.
    pub fn load(path: &Path) -> History {
        let items = read(path)
            .map(|text| History::parse(&text))
            .unwrap_or_default();
        History {
            items,
            path: Some(path.to_path_buf()),
        }
    }

    /// The visits in `text`, a history file's.
    fn parse(text: &str) -> Vec<Visit> {
        let mut items: Vec<Visit> = text
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(3, '\t');
                let at = fields.next()?.parse().ok()?;
                let url = fields.next()?.to_string();
                let title = fields.next().unwrap_or("").to_string();
                kept(&url).then_some(Visit { url, title, at })
            })
            .collect();
        if items.len() > MAX_VISITS {
            items.drain(..items.len() - MAX_VISITS);
        }
        items
    }

    /// The visits, oldest first.
    pub fn items(&self) -> &[Visit] {
        &self.items
    }

    /// A visit to `url`, now. The page being read again (a reload, its
    /// title arriving) is the same visit, with its title brought up to
    /// date.
    pub fn record(&mut self, url: &str, title: &str) -> io::Result<()> {
        self.record_at(url, title, now())
    }

    /// [`record`](Self::record), at a given time (seconds since the Unix
    /// epoch).
    pub fn record_at(&mut self, url: &str, title: &str, at: u64) -> io::Result<()> {
        if !kept(url) {
            return Ok(());
        }
        let (url, title) = (field(url), field(title));
        // (Longer than the whole file may be: keeping it would cost every
        // other visit.)
        if (url.len() + title.len()) as u64 > MAX_FILE / 2 {
            return Ok(());
        }
        match self.items.last_mut() {
            Some(last) if last.url == url => {
                if last.title == title {
                    return Ok(());
                }
                last.title = title;
            }
            _ => self.items.push(Visit { url, title, at }),
        }
        // The newest that fit, in number and in the file's size.
        let mut left = MAX_FILE;
        let fit = self.items.iter().rev().take(MAX_VISITS).take_while(|v| {
            let fits = v.size() <= left;
            left = left.saturating_sub(v.size());
            fits
        });
        let over = self.items.len() - fit.count();
        self.items.drain(..over);
        self.save()
    }

    /// The visits that hold every word of `query` in their address or
    /// title, without case: newest first, each address once (its latest
    /// visit). An empty query is every address.
    pub fn search(&self, query: &str) -> Vec<&Visit> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut seen = std::collections::HashSet::new();
        self.items
            .iter()
            .rev()
            .filter(|v| {
                let (url, title) = (v.url.to_lowercase(), v.title.to_lowercase());
                words.iter().all(|w| url.contains(w) || title.contains(w))
            })
            .filter(|v| seen.insert(v.url.as_str()))
            .collect()
    }

    /// Forget every visit to `url`.
    pub fn remove(&mut self, url: &str) -> io::Result<()> {
        self.items.retain(|v| v.url != url);
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut text = String::new();
        for v in &self.items {
            text.push_str(&format!("{}\t{}\t{}\n", v.at, v.url, v.title));
        }
        crate::own_files::write(path, text.as_bytes())
    }
}

/// One tab: where it is, and what it is called.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabEntry {
    /// Its address.
    pub url: String,
    /// Its page's title (empty: none yet).
    pub title: String,
    /// Its number in this run, never used twice: what its page in the
    /// browser is known by. Not kept in the session file.
    pub id: u64,
}

impl TabEntry {
    /// What the tab is called in a list: its title, else its address.
    pub fn name(&self) -> &str {
        if self.title.trim().is_empty() {
            &self.url
        } else {
            &self.title
        }
    }
}

/// The tabs open, the one in front, and the ones closed that can be
/// opened again (the last closed last).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tabs {
    tabs: Vec<TabEntry>,
    active: usize,
    closed: Vec<TabEntry>,
    path: Option<PathBuf>,
    /// The next tab's number.
    next_id: u64,
}

impl Default for Tabs {
    fn default() -> Tabs {
        Tabs {
            tabs: vec![TabEntry::default()],
            active: 0,
            closed: Vec::new(),
            path: None,
            next_id: 1,
        }
    }
}

impl Tabs {
    /// The session kept in `path` (one empty tab when there is none),
    /// saved there on every change.
    pub fn load(path: &Path) -> Tabs {
        let mut tabs = read(path)
            .map(|text| Tabs::parse(&text))
            .unwrap_or_default();
        tabs.path = Some(path.to_path_buf());
        tabs
    }

    /// A session that is saved to `path` from now on, starting from one
    /// empty tab: what was there is not read (restoring is off).
    pub fn fresh(path: &Path) -> Tabs {
        Tabs {
            path: Some(path.to_path_buf()),
            ..Tabs::default()
        }
    }

    fn parse(text: &str) -> Tabs {
        let mut out = Tabs {
            tabs: Vec::new(),
            ..Tabs::default()
        };
        let mut active = 0;
        for line in text.lines() {
            let mut fields = line.splitn(3, '\t');
            let entry = |fields: &mut std::str::SplitN<'_, char>| {
                let url = fields.next()?.to_string();
                let title = fields.next().unwrap_or("").to_string();
                kept(&url).then_some(TabEntry { url, title, id: 0 })
            };
            match fields.next() {
                Some("active") => active = fields.next().and_then(|n| n.parse().ok()).unwrap_or(0),
                Some("tab") if out.tabs.len() < MAX_TABS => out.tabs.extend(entry(&mut fields)),
                Some("closed") if out.closed.len() < MAX_CLOSED => {
                    out.closed.extend(entry(&mut fields))
                }
                _ => {}
            }
        }
        if out.tabs.is_empty() {
            out.tabs.push(TabEntry::default());
        }
        for (n, tab) in out.tabs.iter_mut().enumerate() {
            tab.id = n as u64;
        }
        out.next_id = out.tabs.len() as u64;
        out.active = active.min(out.tabs.len() - 1);
        out
    }

    /// The tabs, in the strip's order.
    pub fn tabs(&self) -> &[TabEntry] {
        &self.tabs
    }

    /// The index of the tab in front.
    pub fn active(&self) -> usize {
        self.active
    }

    /// The tab in front.
    pub fn current(&self) -> &TabEntry {
        &self.tabs[self.active]
    }

    /// The tabs closed, the last closed last.
    pub fn closed(&self) -> &[TabEntry] {
        &self.closed
    }

    /// Whether the session holds a page to restore.
    pub fn restorable(&self) -> bool {
        self.tabs.iter().any(|t| kept(&t.url))
    }

    /// The page in front is now `url`, titled `title`.
    pub fn set_current(&mut self, url: &str, title: &str) {
        let (url, title) = (field(url), field(title));
        let tab = &mut self.tabs[self.active];
        if tab.url == url && tab.title == title {
            return;
        }
        *tab = TabEntry {
            url,
            title,
            id: tab.id,
        };
        self.save();
    }

    /// A new tab at `url`, after the one in front, now in front.
    pub fn open(&mut self, url: &str) {
        self.active += 1;
        self.tabs.insert(
            self.active,
            TabEntry {
                url: field(url),
                title: String::new(),
                id: self.next_id,
            },
        );
        self.next_id += 1;
        self.save();
    }

    /// The tab `by` places on (back when negative), round the ends, now
    /// in front. `None` with one tab.
    pub fn step(&mut self, by: isize) -> Option<&TabEntry> {
        let n = self.tabs.len() as isize;
        if n < 2 {
            return None;
        }
        self.active = (self.active as isize + by).rem_euclid(n) as usize;
        self.save();
        Some(self.current())
    }

    /// Tab `index`, now in front. `None` when it is not there, or is in
    /// front already.
    pub fn go(&mut self, index: usize) -> Option<&TabEntry> {
        if index >= self.tabs.len() || index == self.active {
            return None;
        }
        self.active = index;
        self.save();
        Some(self.current())
    }

    /// Close tab `index`: the tab now in front, when that changed (the
    /// one in front was closed: the one after it, else the one before).
    /// The last tab is not closed (`Err`).
    pub fn close(&mut self, index: usize) -> Result<Option<&TabEntry>, &'static str> {
        if index >= self.tabs.len() {
            return Ok(None);
        }
        if self.tabs.len() == 1 {
            return Err("The last tab stays: quit closes it.");
        }
        let gone = self.tabs.remove(index);
        if kept(&gone.url) {
            self.closed.push(gone);
            if self.closed.len() > MAX_CLOSED {
                self.closed.remove(0);
            }
        }
        let front = index == self.active;
        if index < self.active || self.active >= self.tabs.len() {
            self.active -= 1;
        }
        self.save();
        Ok(front.then(|| self.current()))
    }

    /// Open the tab closed last again, after the one in front, now in
    /// front. `None` when none was closed.
    pub fn reopen(&mut self) -> Option<&TabEntry> {
        let mut tab = self.closed.pop()?;
        // (A tab of its own again: the page it had is gone.)
        tab.id = self.next_id;
        self.next_id += 1;
        self.active += 1;
        self.tabs.insert(self.active, tab);
        self.save();
        Some(self.current())
    }

    /// (A session that cannot be written is not worth stopping for: the
    /// tabs are still there, and the next change tries again.)
    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let mut text = format!("active\t{}\n", self.active);
        for (kind, list) in [("tab", &self.tabs), ("closed", &self.closed)] {
            // (As many as are read back.)
            for t in list.iter().take(MAX_TABS) {
                text.push_str(&format!("{kind}\t{}\t{}\n", t.url, t.title));
            }
        }
        let _ = crate::own_files::write(path, text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visit_is_kept_once_while_the_page_stays_and_searched_by_words() {
        let mut h = History::default();
        h.record_at("https://a.example/one", "", 1).unwrap();
        // Its title arrives: the same visit.
        h.record_at("https://a.example/one", "One page", 2).unwrap();
        h.record_at("https://b.example/two", "Second\tpage", 3)
            .unwrap();
        h.record_at("https://a.example/one", "One page", 4).unwrap();
        // The browser's own pages are not history.
        h.record_at("about:blank", "", 5).unwrap();
        assert_eq!(h.items().len(), 3);
        assert_eq!(h.items()[0].title, "One page");
        assert_eq!(h.items()[1].title, "Second page");
        // Newest first, each address once.
        let all: Vec<&str> = h.search("").iter().map(|v| v.url.as_str()).collect();
        assert_eq!(all, ["https://a.example/one", "https://b.example/two"]);
        // Every word, in the address or the title, without case.
        let found = h.search("SECOND b.example");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "https://b.example/two");
        assert!(h.search("second a.example").is_empty());
        h.remove("https://a.example/one").unwrap();
        assert_eq!(h.items().len(), 1);
    }

    #[test]
    fn a_history_file_reads_back_and_skips_what_it_cannot_read() {
        let dir = std::env::temp_dir().join(format!("noctiluca-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.tsv");
        let mut h = History::load(&path);
        assert!(h.items().is_empty());
        h.record_at("https://a.example/", "A", 7).unwrap();
        h.record_at("https://b.example/", "B", 8).unwrap();
        assert_eq!(History::load(&path).items(), h.items());
        std::fs::write(&path, "junk\n9\thttps://c.example/\tC\nx\ty\tz\n").unwrap();
        let read = History::load(&path);
        assert_eq!(read.items().len(), 1);
        assert_eq!(read.items()[0].url, "https://c.example/");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn the_files_and_the_directory_made_for_them_are_the_owners_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let base = std::env::temp_dir().join(format!("noctiluca-modes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let dir = base.join("noctiluca");
        let (visits, session) = (dir.join("history.tsv"), dir.join("session.tsv"));
        let mut h = History::load(&visits);
        h.record_at("https://a.example/", "A", 7).unwrap();
        Tabs::load(&session).open("https://a.example/");
        assert_eq!((mode(&visits), mode(&session)), (0o600, 0o600));
        assert_eq!(mode(&dir), 0o700);
        // A file others could read is written anew as the owner's only; a
        // directory that was there keeps its mode.
        std::fs::set_permissions(&visits, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        h.record_at("https://b.example/", "B", 8).unwrap();
        assert_eq!((mode(&visits), mode(&dir)), (0o600, 0o755));
        assert_eq!(mode(&base), 0o755);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "a file left");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_history_file_stays_small_enough_to_be_read_back() {
        let dir = std::env::temp_dir().join(format!("noctiluca-large-{}", std::process::id()));
        let path = dir.join("history.tsv");
        let mut h = History::default();
        let long = "x".repeat(4000);
        for n in 0..2200 {
            h.record_at(&format!("https://a.example/{n}/{long}"), "A", n)
                .unwrap();
        }
        h.path = Some(path.clone());
        h.record_at("https://last.example/", "Last", 9000).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_FILE);
        // The oldest went, and only as many as had to.
        let back = History::load(&path);
        assert_eq!(back.items(), h.items());
        assert!(back.items().len() > 2000, "{}", back.items().len());
        assert_eq!(back.items().last().unwrap().title, "Last");
        // One visit larger than the file may be is not kept, and costs
        // none of the others.
        h.path = None;
        let kept = h.items().len();
        h.record_at(
            &format!("https://b.example/{}", "y".repeat(9 << 20)),
            "",
            9001,
        )
        .unwrap();
        assert_eq!(h.items().len(), kept);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tabs_open_step_close_and_reopen() {
        let mut t = Tabs::default();
        assert!(!t.restorable());
        assert!(t.step(1).is_none());
        assert!(t.close(0).is_err());
        t.set_current("https://a.example/", "A");
        t.open("https://b.example/");
        t.set_current("https://b.example/", "B");
        t.open("https://c.example/");
        assert_eq!((t.tabs().len(), t.active()), (3, 2));
        // Round the ends.
        assert_eq!(t.step(1).unwrap().url, "https://a.example/");
        assert_eq!(t.step(-1).unwrap().url, "https://c.example/");
        assert_eq!(t.go(1).unwrap().name(), "B");
        assert!(t.go(1).is_none());
        // Closing the tab in front shows the one after it; closing
        // another leaves the one in front.
        assert_eq!(t.close(1).unwrap().unwrap().url, "https://c.example/");
        assert_eq!(t.close(0).unwrap(), None);
        assert_eq!(t.current().url, "https://c.example/");
        // The last closed comes back first, beside the one in front.
        assert_eq!(t.reopen().unwrap().url, "https://a.example/");
        assert_eq!(t.reopen().unwrap().url, "https://b.example/");
        assert!(t.reopen().is_none());
        assert_eq!(t.tabs().len(), 3);
    }

    #[test]
    fn a_session_file_restores_its_tabs() {
        let dir = std::env::temp_dir().join(format!("noctiluca-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.tsv");
        let mut t = Tabs::load(&path);
        assert!(!t.restorable());
        t.set_current("https://a.example/", "A");
        t.open("https://b.example/");
        t.open("https://c.example/");
        t.close(2).unwrap();
        let back = Tabs::load(&path);
        assert!(back.restorable());
        assert_eq!(back.tabs().len(), 2);
        assert_eq!(back.current().url, "https://b.example/");
        assert_eq!(back.closed().len(), 1);
        // Restoring off: the file is not read, and is written anew.
        let fresh = Tabs::fresh(&path);
        assert!(!fresh.restorable());
        // A file of junk is one empty tab.
        std::fs::write(&path, "active\t9\nnonsense\n").unwrap();
        assert_eq!(Tabs::load(&path).tabs().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
