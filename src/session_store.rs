//! Cross-session persistence of the process journal and the paste marks.
//!
//! Two stores, split by what they may contain:
//!
//! - The **journal** (`<document>.journal.jsonl`) sits beside the document so
//!   it moves with the work and the writer can see it. Metadata only.
//! - The **paste marks** hold the original pasted text, which claim-to-own
//!   needs to measure rewriting. That is prose, so it never goes in the journal
//!   or beside a document that may be shared: it lives in the user's state dir,
//!   `0600` on Unix, and is deleted once every paste is resolved.
//!
//! A crate-level helper like `fs_util`: used by the TUI and the headless CLI.

use std::ffi::OsString;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::journal::{ParsedJournal, parse_journal, to_lines};
use crate::core::process_event::ProcessEvent;
use crate::editor::Region;

// --- journal ---------------------------------------------------------------

/// The journal beside `doc`, or `None` for an unnamed buffer. The full file
/// name is kept so `essay.qmd` and `essay.md` don't share a journal.
pub fn journal_path(doc: &Path) -> Option<PathBuf> {
    let mut name = OsString::from(doc.file_name()?);
    name.push(".journal.jsonl");
    Some(doc.with_file_name(name))
}

/// Read a journal; `Ok(None)` when there is none. Invalid UTF-8 surfaces as
/// unreadable entries rather than hiding the entries around it.
pub fn read_journal(path: &Path) -> io::Result<Option<ParsedJournal>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(parse_journal(&String::from_utf8_lossy(&bytes)))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Append events to a JSON Lines journal, creating it if missing. On failure
/// the file is cut back to its previous length, so a full disk can't leave half
/// an entry behind and a retry can't duplicate the ones that did fit.
pub fn append_journal(path: &Path, events: &[ProcessEvent]) -> io::Result<()> {
    let mut data = to_lines(events).map_err(io::Error::other)?;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)?;
    let len = file.metadata()?.len();
    if len > 0 {
        // A file edited by hand may lack its final newline; don't glue onto it.
        let mut last = [0u8];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            data.insert(0, '\n');
        }
    }
    file.write_all(data.as_bytes()).inspect_err(|_| {
        let _ = file.set_len(len);
    })
}

/// Rename a journal out of the way without losing it, returning the new path.
pub fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%6f");
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{stamp}.bak"));
    let to = PathBuf::from(name);
    std::fs::rename(path, &to)?;
    Ok(to)
}

// --- paste marks -----------------------------------------------------------

/// The unresolved pastes in a document, as of its last save.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedMarks {
    /// The document's absolute path, to recognise a rename.
    pub doc: PathBuf,
    /// Fingerprint of the saved text: the offsets hold only while it matches.
    pub text_hash: u64,
    pub regions: Vec<Region>,
}

impl SavedMarks {
    pub fn new(doc: &Path, text: &str, regions: Vec<Region>) -> Self {
        Self {
            doc: absolute(doc),
            text_hash: hash(text.as_bytes()),
            regions,
        }
    }

    pub fn matches(&self, text: &str) -> bool {
        self.text_hash == hash(text.as_bytes())
    }
}

/// Where paste marks are kept, or `None` with no resolvable state dir.
pub fn marks_dir() -> Option<PathBuf> {
    Some(crate::state_dir()?.join("whetstone").join("paste-marks"))
}

pub fn marks_path(dir: &Path, doc: &Path) -> PathBuf {
    let key = hash(absolute(doc).as_os_str().as_encoded_bytes());
    dir.join(format!("{key:016x}.json"))
}

/// The marks saved for `doc`, if any can be read.
pub fn load_marks(dir: &Path, doc: &Path) -> Option<SavedMarks> {
    read_marks(&marks_path(dir, doc))
}

/// Store `marks`, or delete the file once nothing is left to resolve — it holds
/// pasted text, so it shouldn't outlive its purpose.
pub fn save_marks(dir: &Path, marks: &SavedMarks) -> io::Result<()> {
    let path = marks_path(dir, &marks.doc);
    if marks.regions.is_empty() {
        return remove_marks(&path);
    }
    let json = serde_json::to_vec(marks).map_err(io::Error::other)?;
    // New files from `atomic_write` are 0600 from the start on Unix.
    crate::fs_util::atomic_write(&path, &json)
}

pub fn remove_marks(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Find marks saved under another path that hold any of `region_ids` — the
/// document was renamed, moved, or copied along with its journal. Region ids
/// are unique across sessions, so a match can't be another document's paste.
pub fn find_moved_marks(dir: &Path, region_ids: &[String]) -> Option<(PathBuf, SavedMarks)> {
    if region_ids.is_empty() {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        let marks = read_marks(&path)?;
        marks
            .regions
            .iter()
            .any(|r| region_ids.contains(&r.id))
            .then_some((path, marks))
    })
}

fn read_marks(path: &Path) -> Option<SavedMarks> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// FNV-1a. These hashes are stored on disk, and std's `DefaultHasher` makes no
/// promise to give the same answer after a toolchain upgrade.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::process_event::ProcessEventType;

    fn ev(id: &str) -> ProcessEvent {
        ProcessEvent {
            id: id.into(),
            ts: "2026-12-29T10:00:00Z".into(),
            kind: ProcessEventType::TypingBurst,
            size: Some(1),
            location: None,
            meta: None,
        }
    }

    fn region(id: &str) -> Region {
        Region {
            id: id.into(),
            from: 0,
            to: 4,
            original: "text".into(),
            survival: 1.0,
        }
    }

    #[test]
    fn append_extends_even_without_a_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = journal_path(&dir.path().join("essay.qmd")).unwrap();
        assert!(path.ends_with("essay.qmd.journal.jsonl"));
        assert!(read_journal(&path).unwrap().is_none());

        append_journal(&path, &[ev("a")]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.trim_end()).unwrap();
        append_journal(&path, &[ev("b"), ev("c")]).unwrap();

        let got = read_journal(&path).unwrap().unwrap();
        assert_eq!(got.unreadable, 0);
        assert_eq!(got.events, vec![ev("a"), ev("b"), ev("c")]);
    }

    #[test]
    fn set_aside_keeps_the_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.journal.jsonl");
        std::fs::write(&path, "damaged").unwrap();
        let to = set_aside(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(to).unwrap(), "damaged");
    }

    #[test]
    fn marks_round_trip_and_are_deleted_when_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("essay.qmd");
        let marks = SavedMarks::new(&doc, "body", vec![region("a-q1")]);
        save_marks(dir.path(), &marks).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(marks_path(dir.path(), &doc)).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }
        let got = load_marks(dir.path(), &doc).unwrap();
        assert_eq!(got, marks);
        assert!(got.matches("body") && !got.matches("body!"));

        let (path, _) = find_moved_marks(dir.path(), &["a-q1".into()]).unwrap();
        assert_eq!(path, marks_path(dir.path(), &doc));
        assert!(find_moved_marks(dir.path(), &["b-q1".into()]).is_none());

        save_marks(dir.path(), &SavedMarks::new(&doc, "body", vec![])).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn hash_is_stable() {
        // Published FNV-1a vectors: changing the function orphans saved marks.
        assert_eq!(hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
