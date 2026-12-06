//! Answers to `fs/read_text_file` and `fs/write_text_file`, kept inside a
//! [`Workspace`]. A [`Client`](crate::Client) calls these from its handlers
//! after its own policy (asking the user before a write, say) has passed.
//!
//! Each refuses a path the workspace does not contain, and anything that is
//! not a regular file (a directory, a FIFO or a device, which would block
//! the handler), with "invalid params". Reads are bounded
//! ([`FsOptions::max_read_bytes`]). A write is made in place, not through a
//! temporary file and a rename, so the file's mode, owner and links are
//! kept; it is not atomic. What the workspace does and does not check is in
//! [`Workspace`]'s docs.
//!
//! ```
//! use rich_acp::fs::{self, FsOptions};
//! use rich_acp::{ReadTextFileRequest, Workspace, WriteTextFileRequest};
//!
//! let dir = std::env::temp_dir().join(format!("rich-acp-fs-doc-{}", std::process::id()));
//! std::fs::create_dir_all(&dir)?;
//! let workspace = Workspace::new(&dir)?;
//! let path = workspace.cwd().join("notes.txt");
//! fs::write_text_file(&workspace, &WriteTextFileRequest::new("s", &path, "one\ntwo\n"))?;
//! let read = ReadTextFileRequest::new("s", &path).line(2);
//! assert_eq!(fs::read_text_file(&workspace, &read, &FsOptions::default())?.content, "two\n");
//! // Written only if the file is still what was reviewed.
//! let edit = WriteTextFileRequest::new("s", &path, "one\n");
//! fs::write_text_file_if(&workspace, &edit, Some("one\ntwo\n"))?;
//! assert!(fs::write_text_file_if(&workspace, &edit, Some("one\ntwo\n")).is_err());
//! # std::fs::remove_dir_all(&dir)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use crate::error::{RpcError, visible};
use crate::schema::{
    ReadTextFileRequest, ReadTextFileResponse, WriteTextFileRequest, WriteTextFileResponse,
};
use crate::workspace::Workspace;

/// How the `fs` helpers bound what they read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FsOptions {
    /// The most bytes [`read_text_file`] reads: 16 MiB by default, as
    /// [`DEFAULT_OUTPUT_LIMIT`](crate::DEFAULT_OUTPUT_LIMIT). A read that
    /// needs more is refused with "invalid params"; one with `line` and
    /// `limit` stops reading at its last line.
    pub max_read_bytes: u64,
}

impl Default for FsOptions {
    fn default() -> FsOptions {
        FsOptions {
            max_read_bytes: 16 << 20,
        }
    }
}

impl FsOptions {
    /// Read at most `bytes` ([`FsOptions::max_read_bytes`]).
    #[must_use]
    pub fn max_read_bytes(mut self, bytes: u64) -> FsOptions {
        self.max_read_bytes = bytes;
        self
    }
}

/// Why [`write_text_file_if`] did not write.
#[derive(Debug)]
#[non_exhaustive]
pub enum WriteError {
    /// The file is no longer what the caller expected: it changed, was
    /// created or was removed since it was read.
    Changed {
        /// The file, resolved.
        path: PathBuf,
    },
    /// The request was refused (outside the workspace, not a regular file)
    /// or the file could not be read or written.
    Refused(RpcError),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Changed { path } => write!(
                f,
                "{} changed since it was read",
                visible(&path.display().to_string())
            ),
            WriteError::Refused(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WriteError::Refused(error) => Some(error),
            WriteError::Changed { .. } => None,
        }
    }
}

impl From<RpcError> for WriteError {
    fn from(error: RpcError) -> WriteError {
        WriteError::Refused(error)
    }
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> WriteError {
        WriteError::Refused(error.into())
    }
}

/// The agent's answer: a changed file is "internal error" ("the file
/// changed while the write was reviewed").
impl From<WriteError> for RpcError {
    fn from(error: WriteError) -> RpcError {
        match error {
            WriteError::Changed { .. } => {
                RpcError::internal("the file changed while the write was reviewed")
            }
            WriteError::Refused(error) => error,
        }
    }
}

/// Refuses an existing path that is not a regular file; whether it exists.
fn regular_or_missing(path: &Path) -> Result<bool, RpcError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(RpcError::invalid_params(format!(
            "not a regular file: {}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Opens an existing regular file to read.
fn open_regular(path: &Path) -> Result<File, RpcError> {
    if !regular_or_missing(path)? {
        return Err(RpcError::not_found(format!("no file {}", path.display())));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(RpcError::invalid_params(format!(
            "not a regular file: {}",
            path.display()
        )));
    }
    Ok(file)
}

/// Reads the file, or the `limit` lines from 1-based `line`, if it is
/// inside the workspace and a regular file. A missing file is "resource not
/// found"; text that is not UTF-8, or a read past
/// [`FsOptions::max_read_bytes`], is "invalid params". Reading stops at the
/// last line asked for.
pub fn read_text_file(
    workspace: &Workspace,
    request: &ReadTextFileRequest,
    options: &FsOptions,
) -> Result<ReadTextFileResponse, RpcError> {
    let path = workspace.check(&request.path)?;
    let start = match request.line {
        Some(0) => return Err(RpcError::invalid_params("lines are numbered from 1")),
        Some(line) => line as usize - 1,
        None => 0,
    };
    let limit = request.limit.map_or(usize::MAX, |limit| limit as usize);
    let max = options.max_read_bytes;
    let mut reader = BufReader::new(open_regular(&path)?.take(max.saturating_add(1)));
    let mut content = Vec::new();
    let mut line = Vec::new();
    let (mut index, mut taken, mut consumed) = (0usize, 0usize, 0u64);
    while taken < limit {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        consumed += n as u64;
        if consumed > max {
            return Err(RpcError::invalid_params(format!(
                "the file is larger than the read limit of {max} bytes"
            )));
        }
        if index >= start {
            content.extend_from_slice(&line);
            taken += 1;
        }
        index += 1;
    }
    let content = String::from_utf8(content)
        .map_err(|_| RpcError::invalid_params("the file is not UTF-8 text"))?;
    Ok(ReadTextFileResponse::new(content))
}

/// Writes the file, creating it (and its directories) if missing, if it is
/// inside the workspace and, when it exists, a regular file. The write is
/// in place and not atomic.
pub fn write_text_file(
    workspace: &Workspace,
    request: &WriteTextFileRequest,
) -> Result<WriteTextFileResponse, RpcError> {
    let path = workspace.check(&request.path)?;
    regular_or_missing(&path)?;
    write_at(&path, &request.content)?;
    Ok(WriteTextFileResponse::default())
}

/// [`write_text_file`], only if the file is still `expected`: its text, or
/// missing for `None`. What a client that reviews a write calls, with the
/// text the review was made against, so that a change made meanwhile (by
/// the user in an editor, say) is not overwritten unseen:
/// [`WriteError::Changed`]. The path is checked again here.
///
/// It compares, then writes: a process changing the file between the two
/// is not caught.
pub fn write_text_file_if(
    workspace: &Workspace,
    request: &WriteTextFileRequest,
    expected: Option<&str>,
) -> Result<WriteTextFileResponse, WriteError> {
    let path = workspace.check(&request.path)?;
    let exists = regular_or_missing(&path)?;
    let unchanged = match (expected, exists) {
        (None, false) => true,
        (Some(expected), true) => {
            // Never more than one byte past what is expected.
            let cap = expected.len() as u64 + 1;
            let mut current = Vec::new();
            open_regular(&path)?.take(cap).read_to_end(&mut current)?;
            current == expected.as_bytes()
        }
        _ => false,
    };
    if !unchanged {
        return Err(WriteError::Changed { path });
    }
    write_at(&path, &request.content)?;
    Ok(WriteTextFileResponse::default())
}

fn write_at(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(content.as_bytes())?;
    file.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> (PathBuf, Workspace) {
        let dir = std::env::temp_dir().join(format!("rich-acp-fs-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let workspace = Workspace::new(&dir).unwrap();
        (dir, workspace)
    }

    #[test]
    fn reads_stop_at_the_limit_and_the_last_line() {
        let (dir, workspace) = scratch("read");
        let path = workspace.cwd().join("big.txt");
        fs::write(&path, "a\nb\nc\n".repeat(100)).unwrap();
        let small = FsOptions::default().max_read_bytes(64);
        let whole = ReadTextFileRequest::new("s", &path);
        let refused = read_text_file(&workspace, &whole, &small).unwrap_err();
        assert_eq!(refused.code, RpcError::INVALID_PARAMS);
        // Two lines from the start fit, whatever the file's size.
        let head = ReadTextFileRequest::new("s", &path).line(2).limit(2);
        assert_eq!(
            read_text_file(&workspace, &head, &small).unwrap().content,
            "b\nc\n"
        );
        let line_zero = ReadTextFileRequest::new("s", &path).line(0);
        assert!(read_text_file(&workspace, &line_zero, &small).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_regular_files_are_read_or_written() {
        let (dir, workspace) = scratch("regular");
        let sub = workspace.cwd().join("sub");
        fs::create_dir_all(&sub).unwrap();
        let read = ReadTextFileRequest::new("s", &sub);
        let refused = read_text_file(&workspace, &read, &FsOptions::default()).unwrap_err();
        assert_eq!(refused.code, RpcError::INVALID_PARAMS);
        let write = WriteTextFileRequest::new("s", &sub, "x");
        assert!(write_text_file(&workspace, &write).is_err());
        let missing = ReadTextFileRequest::new("s", workspace.cwd().join("gone"));
        let refused = read_text_file(&workspace, &missing, &FsOptions::default()).unwrap_err();
        assert_eq!(refused.code, RpcError::RESOURCE_NOT_FOUND);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_waiting() {
        let (dir, workspace) = scratch("fifo");
        let fifo = workspace.cwd().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|status| status.success()) {
            return;
        }
        let read = ReadTextFileRequest::new("s", &fifo);
        assert!(read_text_file(&workspace, &read, &FsOptions::default()).is_err());
        let write = WriteTextFileRequest::new("s", &fifo, "x");
        assert!(write_text_file(&workspace, &write).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_conditional_write_refuses_a_changed_file() {
        let (dir, workspace) = scratch("if");
        let path = workspace.cwd().join("a.txt");
        let write = WriteTextFileRequest::new("s", &path, "new");
        // Expected missing, and missing: written.
        write_text_file_if(&workspace, &write, None).unwrap();
        // Expected missing, but there: refused.
        assert!(matches!(
            write_text_file_if(&workspace, &write, None),
            Err(WriteError::Changed { .. })
        ));
        // Changed meanwhile: refused, and the change kept.
        fs::write(&path, "edited elsewhere").unwrap();
        let again = WriteTextFileRequest::new("s", &path, "agent's");
        let refused = write_text_file_if(&workspace, &again, Some("new")).unwrap_err();
        assert!(matches!(refused, WriteError::Changed { .. }), "{refused}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "edited elsewhere");
        // A longer file with the expected text as its start is a change.
        assert!(write_text_file_if(&workspace, &again, Some("edited")).is_err());
        write_text_file_if(&workspace, &again, Some("edited elsewhere")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "agent's");
        let rpc: RpcError = WriteError::Changed { path }.into();
        assert_eq!(rpc.code, RpcError::INTERNAL_ERROR);
        let _ = fs::remove_dir_all(dir);
    }
}
