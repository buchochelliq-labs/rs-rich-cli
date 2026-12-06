//! [`Error`]: what the library's fallible calls return.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Why starting the browser, reading a page, or loading the config or the
/// bookmarks failed.
///
/// Each kind's message is written for the user. `io::Error: From<Error>`
/// keeps `?` working in a function that returns `io::Result`.
///
/// ```
/// use noctiluca::config::Config;
///
/// match Config::parse("[media]\nfps = = 3\n") {
///     Err(noctiluca::Error::Config { line, .. }) => assert_eq!(line, Some(2)),
///     other => panic!("{other:?}"),
/// }
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No Chrome or Chromium was found: none named, none on the usual
    /// paths, `RICH_EMBED_CHROME` unset.
    NoBrowser,
    /// The browser would not start with its sandbox, which Chrome refuses
    /// to run as root: run as a normal user.
    Sandbox(io::Error),
    /// The browser failed to start, stopped, or its page crashed.
    Browser(io::Error),
    /// The page did not load and settle in the time given.
    Timeout {
        /// The address asked for.
        url: String,
    },
    /// A file of Noctiluca's (`config.toml`, `bookmarks.toml`) is not
    /// valid TOML, or is over its size limit.
    #[non_exhaustive]
    Config {
        /// The file, when it was read from one.
        path: Option<PathBuf>,
        /// The line (from 1) the problem is on, when known.
        line: Option<usize>,
        /// What is wrong.
        message: String,
    },
    /// Reading or writing a file failed.
    Io(io::Error),
}

impl Error {
    /// A [`Error::Config`] for `text`'s TOML error.
    pub(crate) fn toml(path: Option<PathBuf>, text: &str, error: &toml::de::Error) -> Error {
        let line = error
            .span()
            .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
        Error::Config {
            path,
            line,
            message: error.message().trim().to_string(),
        }
    }

    /// A [`Error::Config`] with no line.
    pub(crate) fn config(path: Option<PathBuf>, message: impl Into<String>) -> Error {
        Error::Config {
            path,
            line: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoBrowser => f.write_str(
                "no Chrome or Chromium found: install one, or name it with --chrome or \
                 RICH_EMBED_CHROME",
            ),
            Error::Sandbox(error) => write!(
                f,
                "{error} (Chrome cannot run its sandbox as root: run Noctiluca as a normal user)"
            ),
            Error::Browser(error) | Error::Io(error) => error.fmt(f),
            Error::Timeout { url } => write!(f, "{url} did not load in time"),
            Error::Config {
                path,
                line,
                message,
            } => {
                if let Some(path) = path {
                    write!(f, "{}: ", path.display())?;
                }
                if let Some(line) = line {
                    write!(f, "line {line}: ")?;
                }
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Sandbox(error) | Error::Browser(error) | Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::Io(error)
    }
}

impl From<Error> for io::Error {
    fn from(error: Error) -> io::Error {
        let kind = match &error {
            Error::NoBrowser => io::ErrorKind::NotFound,
            Error::Sandbox(e) | Error::Browser(e) | Error::Io(e) => e.kind(),
            Error::Timeout { .. } => io::ErrorKind::TimedOut,
            Error::Config { .. } => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toml_error_names_its_line() {
        let text = "a = 1\nb = \n";
        let error = text.parse::<toml::Table>().unwrap_err();
        let Error::Config { line, message, .. } = Error::toml(None, text, &error) else {
            panic!("not a config error");
        };
        assert_eq!(line, Some(2));
        assert!(!message.is_empty());
    }

    #[test]
    fn io_errors_keep_their_source_and_kind() {
        let error = Error::Browser(io::Error::new(io::ErrorKind::BrokenPipe, "gone"));
        assert!(std::error::Error::source(&error).is_some());
        assert_eq!(io::Error::from(error).kind(), io::ErrorKind::BrokenPipe);
        let timeout = io::Error::from(Error::Timeout { url: "x".into() });
        assert_eq!(timeout.kind(), io::ErrorKind::TimedOut);
    }
}
