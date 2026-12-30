//! Disclosure export — render a human-readable "how this was written" record
//! from the process-event stream.
//!
//! Ported from `composer/src/core/disclosure.ts`. Metadata-only by
//! construction: the input stream never contains prose, so neither can the
//! output. The forbidden-label guard runs over the rendered document before it
//! is returned.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::DateTime;

use crate::core::labels::assert_no_forbidden_labels;
use crate::core::process_event::{ProcessEvent, ProcessEventType, meta_bool, meta_string};

/// The honest scoping note — friction, not proof (ADR-009). It names the
/// journal's coverage because a journal can be missing, partial, or newer than
/// the document: without that, it reads as the document's whole history.
pub const SCOPING_NOTE: &str = "This is a record of how the piece was written in Whetstone — evidence of process, not proof of authorship. The record is local and self-reported, and is not tamper-evident: anyone with the file can edit or delete entries. It covers only the activity in the journal it was made from: anything done outside Whetstone, or before the journal began, is not included.";

/// Composition breakdown derivable from the metadata-only event stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composition {
    /// Characters typed in the composer (sum of typing_burst sizes).
    pub typed_chars: u32,
    /// Characters pasted at-or-above the quarantine threshold.
    pub pasted_chars: u32,
    /// Of the quarantined pastes: how many were rewritten until owned.
    pub pastes_claimed: u32,
    /// Of the quarantined pastes: how many were attributed as quotations.
    pub pastes_attributed: u32,
    /// Quarantined pastes whose mark was never cleared.
    pub pastes_unclaimed: u32,
    /// Total quarantined paste count.
    pub paste_count: u32,
    /// Fraction of (typed + pasted) chars that were typed. 1.0 when nothing entered.
    pub typed_ratio: f64,
}

/// Compute the composition breakdown from a document's event stream.
pub fn compute_composition(events: &[ProcessEvent]) -> Composition {
    let mut typed_chars = 0u32;
    let mut pasted_chars = 0u32;
    // `quarantined` is the set of pastes currently present in the document;
    // `resolved` maps each to its outcome (true = claimed, false = attributed).
    // A paste removed via undo is dropped from both, so it stops counting.
    let mut resolved: BTreeMap<String, bool> = BTreeMap::new();
    let mut quarantined: HashSet<String> = HashSet::new();

    for e in events {
        let region_id = meta_string(e.meta.as_ref(), "regionId").map(|s| s.to_string());
        match e.kind {
            ProcessEventType::TypingBurst => {
                typed_chars += e.size.unwrap_or(0);
            }
            // Every paste is counted once here (including sub-threshold pastes
            // that are never quarantined), so the typed/pasted split is honest.
            ProcessEventType::PasteDetected => {
                pasted_chars += e.size.unwrap_or(0);
            }
            ProcessEventType::PasteQuarantined => {
                if let Some(id) = region_id {
                    // A re-instated paste (redo, or undo of its deletion) starts
                    // unclaimed again — clear any stale resolution.
                    resolved.remove(&id);
                    quarantined.insert(id);
                }
            }
            ProcessEventType::PasteClaimed => {
                if let Some(id) = region_id {
                    resolved.insert(id, true);
                }
            }
            ProcessEventType::PasteAttributed => {
                if let Some(id) = region_id {
                    resolved.insert(id, false);
                }
            }
            ProcessEventType::PasteRemoved => {
                if let Some(id) = region_id {
                    quarantined.remove(&id);
                    resolved.remove(&id);
                }
            }
            _ => {}
        }
    }

    let paste_count = quarantined.len() as u32;
    let mut pastes_claimed = 0u32;
    let mut pastes_attributed = 0u32;
    for (id, &claimed) in &resolved {
        // A resolution for a paste no longer present doesn't count.
        if !quarantined.contains(id) {
            continue;
        }
        if claimed {
            pastes_claimed += 1;
        } else {
            pastes_attributed += 1;
        }
    }
    let pastes_unclaimed = paste_count
        .saturating_sub(pastes_claimed)
        .saturating_sub(pastes_attributed);

    let total = typed_chars + pasted_chars;
    let typed_ratio = if total == 0 {
        1.0
    } else {
        typed_chars as f64 / total as f64
    };

    Composition {
        typed_chars,
        pasted_chars,
        pastes_claimed,
        pastes_attributed,
        pastes_unclaimed,
        paste_count,
        typed_ratio,
    }
}

/// The stated claim, from the most recent `claim_set` event (if any).
pub fn extract_claim(events: &[ProcessEvent]) -> Option<String> {
    events.iter().rev().find_map(|e| {
        if e.kind == ProcessEventType::ClaimSet {
            meta_string(e.meta.as_ref(), "claim").map(|s| s.to_string())
        } else {
            None
        }
    })
}

/// When the recorded work happened, over every session in the journal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionSpan {
    pub start: Option<String>,
    pub end: Option<String>,
    /// Time within sessions only — the days between them don't count.
    pub minutes: i64,
    pub sessions: usize,
}

pub fn session_span(events: &[ProcessEvent]) -> SessionSpan {
    if events.is_empty() {
        return SessionSpan::default();
    }
    let start = events.first().unwrap().ts.clone();
    let end = events.last().unwrap().ts.clone();
    let sessions = events
        .iter()
        .filter(|e| e.kind == ProcessEventType::SessionStart)
        .count();
    // A headless consult can be appended long after the editor closed; it must
    // not stretch the session before it.
    let timed: Vec<&ProcessEvent> = events
        .iter()
        .filter(|e| sessions == 0 || meta_bool(e.meta.as_ref(), "headless") != Some(true))
        .collect();
    let ms: i64 = timed
        .chunk_by(|_, next| next.kind != ProcessEventType::SessionStart)
        .map(|s| match (parse_ts(s[0]), parse_ts(s[s.len() - 1])) {
            (Some(a), Some(b)) => (b - a).num_milliseconds().max(0),
            _ => 0,
        })
        .sum();
    SessionSpan {
        start: Some(start),
        end: Some(end),
        minutes: (ms as f64 / 60000.0).round() as i64,
        sessions: sessions.max(1),
    }
}

fn parse_ts(e: &ProcessEvent) -> Option<DateTime<chrono::FixedOffset>> {
    DateTime::parse_from_rfc3339(&e.ts).ok()
}

/// What the journal knows it is missing: text that predates it, edits made
/// elsewhere, and entries lost to damage. A reader can't see these gaps from
/// the totals, so the disclosure has to say them.
fn coverage_gaps(events: &[ProcessEvent]) -> Vec<String> {
    let mut notes = Vec::new();
    // The document's last known length on disk, once a session has recorded it.
    let mut on_disk: Option<u32> = None;
    let mut outside_edits = 0u32;
    let mut lost: Option<u32> = None;
    let mut lost_unknown = false;
    for e in events {
        match (e.kind, e.size) {
            (ProcessEventType::SessionStart, Some(len)) => {
                match on_disk {
                    None if len > 0 => notes.push(format!(
                        "- The document already contained {len} characters when this record \
                         began. How they were written is not recorded."
                    )),
                    Some(prev) if prev != len => outside_edits += 1,
                    _ => {}
                }
                on_disk = Some(len);
            }
            (ProcessEventType::DocumentSaved, Some(len)) => on_disk = Some(len),
            (ProcessEventType::JournalRecovered, Some(n)) => lost = Some(lost.unwrap_or(0) + n),
            (ProcessEventType::JournalRecovered, None) => lost_unknown = true,
            _ => {}
        }
    }
    if outside_edits > 0 {
        notes.push(format!(
            "- The document's length changed between sessions {outside_edits} time(s), so it was \
             edited outside this record."
        ));
    }
    if let Some(n) = lost {
        notes.push(format!(
            "- {n} journal entries could not be read and are missing from this record."
        ));
    }
    if lost_unknown {
        notes.push(
            "- An earlier journal could not be read, so its activity is missing from this record."
                .to_string(),
        );
    }
    notes
}

/// Summary of cloud-coaching usage, derived from `coach_consult` events.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoachingSummary {
    pub total: u32,
    pub refused: u32,
    pub providers: Vec<String>,
}

pub fn summarize_coaching(events: &[ProcessEvent]) -> CoachingSummary {
    let mut total = 0u32;
    let mut refused = 0u32;
    let mut providers: BTreeSet<String> = BTreeSet::new();
    for e in events {
        if e.kind != ProcessEventType::CoachConsult {
            continue;
        }
        total += 1;
        if meta_bool(e.meta.as_ref(), "refused") == Some(true) {
            refused += 1;
        }
        if let (Some(provider), Some(model)) = (
            meta_string(e.meta.as_ref(), "provider"),
            meta_string(e.meta.as_ref(), "model"),
        ) {
            providers.insert(format!("{provider}: {model}"));
        }
    }
    CoachingSummary {
        total,
        refused,
        providers: providers.into_iter().collect(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisclosureDoc {
    pub markdown: String,
    pub scoping_note: String,
}

fn pct(ratio: f64) -> String {
    format!("{}%", (ratio * 100.0).round() as i64)
}

/// Render the disclosure document. Returns an error if the result would
/// contain proof-of-personhood language (forbidden-label guard).
pub fn render_disclosure(doc_id: &str, events: &[ProcessEvent]) -> Result<DisclosureDoc, String> {
    let claim = extract_claim(events);
    let comp = compute_composition(events);
    let span = session_span(events);

    let mut lines: Vec<String> = vec![
        "# How this was written".to_string(),
        String::new(),
        format!("Document: `{doc_id}`"),
    ];

    if let (Some(s), Some(e)) = (span.start.as_ref(), span.end.as_ref()) {
        lines.push(if span.sessions > 1 {
            format!(
                "Sessions: {}, {s} → {e} (~{} min in total)",
                span.sessions, span.minutes
            )
        } else {
            format!("Session: {s} → {e} (~{} min)", span.minutes)
        });
    }

    lines.push(String::new());
    lines.push("## Stated claim".to_string());
    lines.push(String::new());
    lines.push(match &claim {
        Some(c) => format!("> {c}"),
        None => "_No claim was recorded._".to_string(),
    });

    lines.push(String::new());
    lines.push("## AI assistance".to_string());
    lines.push(String::new());
    let coaching = summarize_coaching(events);
    if coaching.total == 0 {
        // "Recorded", not "used": the journal can't speak for other sessions.
        lines.push(
            "No AI assistance was recorded in the activity this document covers.".to_string(),
        );
    } else {
        let consult_phrase = if coaching.total == 1 {
            "1 coaching consult".to_string()
        } else {
            format!("{} coaching consults", coaching.total)
        };
        lines.push(format!(
            "- {consult_phrase} ({}). Coaching returns structural observations and questions only; the tool does not write or rewrite prose.",
            coaching.providers.join("; ")
        ));
        if coaching.refused > 0 {
            lines.push(format!(
                "- {} response(s) were withheld by the coaching guard.",
                coaching.refused
            ));
        }
    }

    // Auditable fail-opens: a judge configured but unreachable, or a prior chat
    // turn screened out of the replayed history. These do not change the
    // coaching totals above (which count consults), but they are surfaced so a
    // reader can see the guard was not always at full strength.
    let judge_down = events
        .iter()
        .filter(|e| e.kind == ProcessEventType::JudgeUnavailable)
        .count() as u32;
    if judge_down > 0 {
        lines.push(format!(
            "- {judge_down} response(s) were shown with the LLM judge unavailable \
             (deterministic guard only).",
        ));
    }
    let history_screened = events
        .iter()
        .filter(|e| e.kind == ProcessEventType::HistoryScreened)
        .count() as u32;
    if history_screened > 0 {
        lines.push(format!(
            "- {history_screened} consult(s) dropped a prior chat turn flagged by the \
             injection screen before sending.",
        ));
    }

    lines.push(String::new());
    lines.push("## Composition".to_string());
    lines.push(String::new());
    lines.push(format!(
        "- Typed in the composer: **{}** characters ({})",
        comp.typed_chars,
        pct(comp.typed_ratio)
    ));
    lines.push(format!(
        "- Pasted from outside: **{}** characters ({})",
        comp.pasted_chars,
        pct(1.0 - comp.typed_ratio)
    ));
    if comp.paste_count > 0 {
        lines.push(format!(
            "  - Pastes rewritten until owned: {}",
            comp.pastes_claimed
        ));
        lines.push(format!(
            "  - Pastes attributed as quotations: {}",
            comp.pastes_attributed
        ));
        lines.push(format!(
            "  - Pastes still marked (unresolved): {}",
            comp.pastes_unclaimed
        ));
    }

    let teach_backs: Vec<&ProcessEvent> = events
        .iter()
        .filter(|e| e.kind == ProcessEventType::TeachBack)
        .collect();
    if !teach_backs.is_empty() {
        let disconnects = teach_backs
            .iter()
            .filter(|e| meta_bool(e.meta.as_ref(), "disconnect") == Some(true))
            .count() as u32;
        let extra = if disconnects > 0 {
            format!(" ({disconnects} marked as hard to summarize)")
        } else {
            String::new()
        };
        lines.push(format!(
            "- Teach-back checkpoints: **{}**{extra}",
            teach_backs.len()
        ));
    }

    let gaps = coverage_gaps(events);
    if !gaps.is_empty() {
        lines.push(String::new());
        lines.push("## Not covered by this record".to_string());
        lines.push(String::new());
        lines.extend(gaps);
    }

    lines.push(String::new());
    lines.push("## Scope of this record".to_string());
    lines.push(String::new());
    lines.push(SCOPING_NOTE.to_string());

    let markdown = lines.join("\n");
    assert_no_forbidden_labels(&markdown, "disclosure export")?;
    Ok(DisclosureDoc {
        markdown,
        scoping_note: SCOPING_NOTE.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::process_event::{Location, MetaValue};

    fn ev(
        kind: ProcessEventType,
        ts: &str,
        size: Option<u32>,
        meta: Vec<(&str, MetaValue)>,
    ) -> ProcessEvent {
        let mut m = crate::core::process_event::Meta::new();
        for (k, v) in meta {
            m.insert(k.into(), v);
        }
        ProcessEvent {
            id: format!("e-{ts}"),
            ts: ts.to_string(),
            kind,
            size,
            location: None,
            meta: if m.is_empty() { None } else { Some(m) },
        }
    }

    #[test]
    fn composition_counts_typed_and_pasted() {
        let events = vec![
            ev(
                ProcessEventType::TypingBurst,
                "2026-06-16T10:00:00Z",
                Some(800),
                vec![],
            ),
            ev(
                ProcessEventType::PasteDetected,
                "2026-06-16T10:00:30Z",
                Some(200),
                vec![],
            ),
            ev(
                ProcessEventType::PasteQuarantined,
                "2026-06-16T10:01:00Z",
                Some(200),
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
            ev(
                ProcessEventType::PasteClaimed,
                "2026-06-16T10:02:00Z",
                None,
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
        ];
        let c = compute_composition(&events);
        assert_eq!(c.typed_chars, 800);
        assert_eq!(c.pasted_chars, 200);
        assert_eq!(c.paste_count, 1);
        assert_eq!(c.pastes_claimed, 1);
        assert_eq!(c.pastes_unclaimed, 0);
        assert!((c.typed_ratio - 0.8).abs() < 1e-9);
    }

    #[test]
    fn removed_paste_stops_counting() {
        // A quarantined paste that is later removed (e.g. undone) must drop out
        // of the composition entirely — not linger as an unclaimed mark.
        let events = vec![
            ev(
                ProcessEventType::PasteQuarantined,
                "2026-06-16T10:00:00Z",
                Some(120),
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
            ev(
                ProcessEventType::PasteRemoved,
                "2026-06-16T10:00:05Z",
                None,
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
        ];
        let c = compute_composition(&events);
        assert_eq!(c.paste_count, 0, "removed paste must not be counted");
        assert_eq!(c.pastes_unclaimed, 0, "removed paste is not unclaimed");
    }

    #[test]
    fn reinstated_paste_is_unclaimed_again() {
        // Quarantine → claim → remove → re-quarantine (redo / undo-of-deletion):
        // the paste is present and unclaimed again, with the stale claim cleared.
        let events = vec![
            ev(
                ProcessEventType::PasteQuarantined,
                "t0",
                Some(120),
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
            ev(
                ProcessEventType::PasteClaimed,
                "t1",
                None,
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
            ev(
                ProcessEventType::PasteRemoved,
                "t2",
                None,
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
            ev(
                ProcessEventType::PasteQuarantined,
                "t3",
                Some(120),
                vec![("regionId", MetaValue::Str("r1".into()))],
            ),
        ];
        let c = compute_composition(&events);
        assert_eq!(c.paste_count, 1);
        assert_eq!(c.pastes_claimed, 0, "the stale claim must be cleared");
        assert_eq!(c.pastes_unclaimed, 1);
    }

    #[test]
    fn empty_journal_does_not_claim_ai_was_never_used() {
        // A journal can be missing or newer than the document, so an empty one
        // must not deny coaching that happened before it.
        let doc = render_disclosure("essay.qmd", &[]).unwrap();
        assert!(!doc.markdown.contains("No AI assistance was used"));
        assert!(doc.markdown.contains("No AI assistance was recorded"));
        assert!(doc.markdown.contains("before the journal began"));
    }

    #[test]
    fn render_includes_claim_and_scoping_note() {
        let events = vec![ev(
            ProcessEventType::ClaimSet,
            "2026-06-16T10:00:00Z",
            None,
            vec![(
                "claim",
                MetaValue::Str("I argue that friction aids learning.".into()),
            )],
        )];
        let doc = render_disclosure("doc-1", &events).unwrap();
        assert!(
            doc.markdown
                .contains("I argue that friction aids learning.")
        );
        assert!(doc.markdown.contains("Scope of this record"));
        assert_eq!(doc.scoping_note, SCOPING_NOTE);
    }

    #[test]
    fn session_span_computes_minutes() {
        let events = vec![
            ev(
                ProcessEventType::SessionStart,
                "2026-06-16T10:00:00Z",
                None,
                vec![],
            ),
            ev(
                ProcessEventType::TypingBurst,
                "2026-06-16T10:12:30Z",
                Some(10),
                vec![],
            ),
        ];
        let span = session_span(&events);
        // 12.5 min rounds half-up to 13 (matches the composer's Math.round).
        assert_eq!(span.minutes, 13);
        assert!(span.minutes >= 12 && span.minutes <= 13);
    }

    #[test]
    fn session_time_excludes_the_gaps_between_sessions() {
        let at = |kind, ts| ev(kind, ts, None, vec![]);
        let events = vec![
            at(ProcessEventType::SessionStart, "2026-06-16T10:00:00Z"),
            at(ProcessEventType::TypingBurst, "2026-06-16T10:10:00Z"),
            // A headless consult hours later belongs to no session.
            ev(
                ProcessEventType::CoachConsult,
                "2026-06-16T20:00:00Z",
                None,
                vec![("headless", MetaValue::Bool(true))],
            ),
            at(ProcessEventType::SessionStart, "2026-06-18T09:00:00Z"),
            at(ProcessEventType::TypingBurst, "2026-06-18T09:05:00Z"),
        ];
        let span = session_span(&events);
        assert_eq!((span.sessions, span.minutes), (2, 15));
        let doc = render_disclosure("d", &events).unwrap();
        assert!(doc.markdown.contains("Sessions: 2,"), "{}", doc.markdown);
    }

    #[test]
    fn gaps_in_the_record_are_disclosed() {
        let at = |kind, size| ev(kind, "2026-06-16T10:00:00Z", size, vec![]);
        use ProcessEventType::{DocumentSaved, JournalRecovered, SessionStart};
        let clean = vec![
            at(SessionStart, Some(0)),
            at(DocumentSaved, Some(500)),
            at(SessionStart, Some(500)),
        ];
        let doc = render_disclosure("d", &clean).unwrap();
        assert!(!doc.markdown.contains("Not covered"), "{}", doc.markdown);

        let gappy = vec![
            at(SessionStart, Some(1200)),
            at(DocumentSaved, Some(1300)),
            at(SessionStart, Some(4000)),
            at(JournalRecovered, Some(3)),
            at(JournalRecovered, None),
        ];
        let md = render_disclosure("d", &gappy).unwrap().markdown;
        assert!(md.contains("already contained 1200 characters"), "{md}");
        assert!(md.contains("changed between sessions 1 time(s)"), "{md}");
        assert!(md.contains("3 journal entries could not be read"), "{md}");
        assert!(md.contains("An earlier journal could not be read"), "{md}");
    }

    #[test]
    fn location_field_is_available() {
        // Guards against accidental removal of the Location type from the API.
        let _loc = Location { from: 0, to: 5 };
    }

    #[test]
    fn judge_unavailable_and_history_screened_surface_in_disclosure() {
        // An auditable fail-open should be visible in the rendered disclosure,
        // not just a transient status-bar message.
        let events = vec![
            ev(
                ProcessEventType::SessionStart,
                "2026-06-16T10:00:00Z",
                None,
                vec![],
            ),
            ev(
                ProcessEventType::CoachConsult,
                "2026-06-16T10:01:00Z",
                Some(40),
                vec![
                    ("refused", MetaValue::Bool(false)),
                    ("provider", MetaValue::Str("openai".into())),
                    ("model", MetaValue::Str("gpt-4o-mini".into())),
                ],
            ),
            ev(
                ProcessEventType::JudgeUnavailable,
                "2026-06-16T10:01:05Z",
                None,
                vec![("model", MetaValue::Str("gpt-4o-mini".into()))],
            ),
            ev(
                ProcessEventType::HistoryScreened,
                "2026-06-16T10:02:00Z",
                Some(1),
                vec![],
            ),
        ];
        let doc = render_disclosure("doc.qmd", &events).unwrap();
        assert!(
            doc.markdown
                .contains("1 response(s) were shown with the LLM judge unavailable")
        );
        assert!(
            doc.markdown
                .contains("1 consult(s) dropped a prior chat turn flagged by the injection screen")
        );
    }
}
