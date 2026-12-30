//! The journal's on-disk encoding, as pure string ↔ event conversion.
//!
//! The editor writes one event per line (JSON Lines) so a session can append
//! without rewriting — or risking — what earlier sessions recorded. Headless
//! `coach --journal` predates that and writes a single JSON array, so both
//! forms are read.

use crate::core::process_event::{ProcessEvent, ProcessEventType, meta_string};

/// Which encoding a journal file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalFormat {
    /// One JSON array holding every event.
    Array,
    /// One JSON event per line.
    Lines,
}

/// What could be read from a journal file.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedJournal {
    pub events: Vec<ProcessEvent>,
    pub format: JournalFormat,
    /// Entries that were present but could not be parsed. Callers must surface
    /// a non-zero count: dropping entries silently would let a damaged journal
    /// read as a clean one.
    pub unreadable: u32,
}

/// Parse a journal, keeping every readable event and counting the rest.
pub fn parse_journal(data: &str) -> ParsedJournal {
    let trimmed = data.trim();
    if trimmed.starts_with('[') {
        let parsed = serde_json::from_str(trimmed);
        return ParsedJournal {
            unreadable: parsed.is_err() as u32,
            events: parsed.unwrap_or_default(),
            format: JournalFormat::Array,
        };
    }
    let mut events = Vec::new();
    let mut unreadable = 0;
    for line in trimmed.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str(line) {
            Ok(e) => events.push(e),
            Err(_) => unreadable += 1,
        }
    }
    ParsedJournal {
        events,
        format: JournalFormat::Lines,
        unreadable,
    }
}

/// Encode events as JSON Lines, each terminated by a newline.
pub fn to_lines(events: &[ProcessEvent]) -> serde_json::Result<String> {
    let mut out = String::new();
    for e in events {
        out.push_str(&serde_json::to_string(e)?);
        out.push('\n');
    }
    Ok(out)
}

/// Whether paste `region_id` was journaled but the document was never saved
/// afterwards — the edit was discarded (or lost to a crash), so the paste is
/// not in the file and must not linger as an unresolved mark.
pub fn paste_never_saved(events: &[ProcessEvent], region_id: &str) -> bool {
    let Some(at) = events.iter().rposition(|e| {
        e.kind == ProcessEventType::PasteQuarantined
            && meta_string(e.meta.as_ref(), "regionId") == Some(region_id)
    }) else {
        return false;
    };
    !events[at..]
        .iter()
        .any(|e| e.kind == ProcessEventType::DocumentSaved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::process_event::{Meta, MetaValue};

    fn ev(kind: ProcessEventType, region: Option<&str>) -> ProcessEvent {
        ProcessEvent {
            id: "e1".into(),
            ts: "2026-12-29T10:00:00Z".into(),
            kind,
            size: Some(7),
            location: None,
            meta: region.map(|r| Meta::from([("regionId".into(), MetaValue::Str(r.into()))])),
        }
    }

    #[test]
    fn both_encodings_round_trip() {
        let events = vec![
            ev(ProcessEventType::TypingBurst, None),
            ev(ProcessEventType::PasteQuarantined, Some("a-q1")),
        ];
        let lines = parse_journal(&to_lines(&events).unwrap());
        assert_eq!((&lines.events, lines.unreadable), (&events, 0));
        assert_eq!(lines.format, JournalFormat::Lines);

        let array = parse_journal(&serde_json::to_string_pretty(&events).unwrap());
        assert_eq!((&array.events, array.unreadable), (&events, 0));
        assert_eq!(array.format, JournalFormat::Array);

        assert_eq!(parse_journal(" \n").events, vec![]);
    }

    #[test]
    fn damage_is_counted_and_readable_events_survive() {
        // A crash mid-append leaves a truncated last line.
        let events = vec![ev(ProcessEventType::TypingBurst, None); 2];
        let mut data = to_lines(&events).unwrap();
        data.push_str("{\"id\":\"e3\",\"ts");
        let p = parse_journal(&data);
        assert_eq!(p.events.len(), 2);
        assert_eq!(p.unreadable, 1);
        assert_eq!(parse_journal("[{\"id\":").unreadable, 1);
    }

    #[test]
    fn paste_counts_as_saved_only_after_a_later_save() {
        let paste = ev(ProcessEventType::PasteQuarantined, Some("a-q1"));
        let save = ev(ProcessEventType::DocumentSaved, None);
        assert!(paste_never_saved(&[save.clone(), paste.clone()], "a-q1"));
        assert!(!paste_never_saved(&[paste.clone(), save], "a-q1"));
        assert!(!paste_never_saved(&[paste], "other"));
    }
}
