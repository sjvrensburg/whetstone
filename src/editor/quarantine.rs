//! Paste-quarantine region store — instrument B (walking-skeleton spec §5).
//!
//! Ports the editor-agnostic core of `composer/src/editor/quarantine.ts` onto
//! our rope-backed transactions. A paste of ≥ [`PASTE_THRESHOLD`] chars is
//! recorded as a tracked [`Region`]; every subsequent transaction remaps the
//! region (leading edge via [`ChangeSet::map_pos`], trailing edge via
//! [`ChangeSet::map_region_end`], so text inserted right at a boundary stays
//! outside the region) and, when little of the original survives, auto-clears
//! it (`is_claimed_to_own`). The UI layer journals the returned [`Outcome`]s as
//! metadata-only events.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::core::ngram::canonical_words;
use crate::core::ownership::{
    CLAIM_SURVIVAL_THRESHOLD, is_claimed_to_own_thresholded, survival_ratio,
};
use crate::editor::transaction::ChangeSet;

/// Pastes at or above this many chars are quarantined (friction level 1
/// default; the friction dial overrides this per-instance).
pub const PASTE_THRESHOLD: usize = 40;

/// A tracked quarantined span. Positions are char offsets in the live document.
/// Serialized only into the private paste-marks file, never the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub id: String,
    pub from: usize,
    pub to: usize,
    /// The original pasted text, kept for the survival comparison only.
    pub original: String,
    /// Last computed survival ratio (how much of the original remains).
    pub survival: f64,
}

/// What a transaction did to a region — the UI maps these to journal events.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Region cleared: rewritten until owned (or deleted outright).
    Claimed {
        id: String,
        survival: f64,
        deleted: bool,
    },
    /// Region still marked, but its survival ratio changed.
    Revised { id: String, survival: f64 },
}

#[derive(Debug)]
pub struct Quarantine {
    regions: Vec<Region>,
    next_id: u64,
    /// Prepended to region ids so they stay unique when a journal spans
    /// sessions; a bare counter would merge two sessions' first pastes.
    id_prefix: String,
    /// Friction-dial trigger: pastes at or above this many chars are tracked.
    paste_threshold: usize,
    /// Friction-dial claim-to-own survival floor (see `ownership`).
    claim_threshold: f64,
}

impl Default for Quarantine {
    fn default() -> Self {
        Self {
            regions: Vec::new(),
            next_id: 0,
            id_prefix: String::new(),
            paste_threshold: PASTE_THRESHOLD,
            claim_threshold: CLAIM_SURVIVAL_THRESHOLD,
        }
    }
}

impl Quarantine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply friction-dial thresholds (ADR-008): the paste-quarantine trigger
    /// and the claim-to-own survival floor.
    pub fn set_thresholds(&mut self, paste_threshold: usize, claim_threshold: f64) {
        self.paste_threshold = paste_threshold;
        self.claim_threshold = claim_threshold;
    }

    /// Scope this session's region ids (see the `id_prefix` field).
    pub fn set_id_prefix(&mut self, prefix: String) {
        self.id_prefix = prefix;
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Replace the tracked regions wholesale (used to restore an undo snapshot).
    pub fn restore_regions(&mut self, regions: Vec<Region>) {
        self.regions = regions;
    }

    /// Re-mark regions saved by an earlier session. With `text` unchanged since
    /// then their offsets still hold; otherwise each is searched for, and one
    /// that no longer survives anywhere is returned as [`Outcome::Claimed`].
    pub fn resume(&mut self, saved: Vec<Region>, text: &str, unchanged: bool) -> Vec<Outcome> {
        let len = text.chars().count();
        let mut outcomes = Vec::new();
        for mut r in saved {
            if unchanged && r.from < r.to && r.to <= len {
                self.regions.push(r);
                continue;
            }
            let mut best = 0.0f64;
            let mut found = false;
            for (from, to) in relocation_candidates(text, len, &r) {
                let slice: String = text.chars().skip(from).take(to - from).collect();
                let surv = survival_ratio(&slice, &r.original);
                best = best.max(surv);
                if !is_claimed_to_own_thresholded(&slice, &r.original, self.claim_threshold) {
                    (r.from, r.to, r.survival) = (from, to, surv);
                    found = true;
                    break;
                }
            }
            if found {
                self.regions.push(r);
            } else {
                outcomes.push(Outcome::Claimed {
                    id: r.id,
                    survival: best,
                    deleted: best == 0.0,
                });
            }
        }
        outcomes
    }

    /// The region containing `pos` (inclusive of the trailing edge).
    pub fn region_at(&self, pos: usize) -> Option<&Region> {
        self.regions
            .iter()
            .find(|r| pos >= r.from && pos < r.to)
            .or_else(|| self.regions.iter().find(|r| r.to > r.from && pos == r.to))
    }

    /// Record a freshly-pasted span. Returns its region id if it met the
    /// threshold (else `None` — the paste was too small to quarantine).
    pub fn record_paste(&mut self, from: usize, to: usize, text: &str) -> Option<String> {
        if text.chars().count() < self.paste_threshold {
            return None;
        }
        self.next_id += 1;
        let id = format!("{}q{}", self.id_prefix, self.next_id);
        self.regions.push(Region {
            id: id.clone(),
            from,
            to,
            original: text.to_string(),
            survival: 1.0,
        });
        Some(id)
    }

    /// Remap all regions through `cs` against the post-edit `current` text,
    /// auto-clearing any that are now claimed-to-own (or fully deleted).
    pub fn apply(&mut self, cs: &ChangeSet, current: &str) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        let mut keep = Vec::new();
        for mut r in self.regions.drain(..) {
            // The leading edge stays left of any boundary insertion; the
            // trailing edge uses region-end mapping, so text pasted or typed
            // exactly after the block neither extends it nor double-marks it
            // (a paste-after-paste yields two independent regions), while a
            // replacement/deletion spanning the edge is still tracked.
            let new_from = cs.map_pos(r.from, -1);
            let new_to = cs.map_region_end(r.to);
            if new_from >= new_to {
                outcomes.push(Outcome::Claimed {
                    id: r.id,
                    survival: 0.0,
                    deleted: true,
                });
                continue;
            }
            r.from = new_from;
            r.to = new_to;
            let slice: String = current.chars().skip(r.from).take(r.to - r.from).collect();
            let surv = survival_ratio(&slice, &r.original);
            if is_claimed_to_own_thresholded(&slice, &r.original, self.claim_threshold) {
                outcomes.push(Outcome::Claimed {
                    id: r.id,
                    survival: surv,
                    deleted: false,
                });
                continue;
            }
            if (surv - r.survival).abs() > 1e-6 {
                outcomes.push(Outcome::Revised {
                    id: r.id.clone(),
                    survival: surv,
                });
                r.survival = surv;
            }
            keep.push(r);
        }
        self.regions = keep;
        outcomes
    }

    /// Drop a region by id (e.g. after attribution as a quotation).
    pub fn remove(&mut self, id: &str) {
        self.regions.retain(|r| r.id != id);
    }
}

/// Spans of `text` (char offsets) where a saved region may now be, best first:
/// a verbatim copy, the densest run of its surviving trigrams, then wherever it
/// used to be — which still catches a paste padded word by word, since that
/// leaves no trigram intact.
fn relocation_candidates(text: &str, len: usize, r: &Region) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let original_len = r.original.chars().count();
    let verbatim = (original_len > 0)
        .then(|| {
            text.match_indices(r.original.as_str())
                .map(|(b, _)| text[..b].chars().count())
                .min_by_key(|from| from.abs_diff(r.from))
        })
        .flatten();
    if let Some(from) = verbatim {
        out.push((from, from + original_len));
    }
    out.extend(densest_trigram_run(text, &r.original));
    let (from, to) = (r.from.min(len), r.to.min(len));
    if from < to {
        out.push((from, to));
    }
    out
}

fn densest_trigram_run(text: &str, original: &str) -> Option<(usize, usize)> {
    let source = canonical_words(original);
    let wanted: HashSet<&[String]> = source.windows(3).collect();

    // Canonical words with their char spans.
    let (mut spans, mut words) = (Vec::new(), Vec::new());
    let (mut chars, mut bytes) = (0, 0);
    for (b, w) in text.unicode_word_indices() {
        chars += text[bytes..b].chars().count();
        let n = w.chars().count();
        spans.push((chars, chars + n));
        words.push(canonical_words(w).concat());
        (chars, bytes) = (chars + n, b + w.len());
    }

    // Group hits, allowing gaps where the writer has inserted new wording but
    // not so wide that an unrelated repeat elsewhere is swept in.
    let max_gap = source.len().max(8);
    let mut best: Option<(usize, usize, usize)> = None; // (hits, first, last)
    let mut run: Option<(usize, usize, usize)> = None;
    for (i, _) in words
        .windows(3)
        .enumerate()
        .filter(|(_, w)| wanted.contains(w))
    {
        run = Some(match run {
            Some((hits, first, last)) if i - last <= max_gap => (hits + 1, first, i),
            _ => (1, i, i),
        });
        if run.map(|r| r.0) > best.map(|b| b.0) {
            best = run;
        }
    }
    best.map(|(_, first, last)| (spans[first].0, spans[last + 2].1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::transaction::Change;

    const PASTE: &str = "The mitochondrion is the powerhouse of the cell because it makes ATP";

    #[test]
    fn records_and_remaps_a_quarantined_paste() {
        let mut q = Quarantine::new();
        let id = q.record_paste(0, PASTE.chars().count(), PASTE).unwrap();
        assert_eq!(q.regions().len(), 1);

        // Insert "Introduction. " before the paste (offset 0) — inclusive map
        // grows the region to cover it; survival stays ~1.0 → not claimed.
        let cs = ChangeSet::single(Change {
            from: 0,
            to: 0,
            insert: "Introduction. ".into(),
        });
        let text = format!("Introduction. {PASTE}");
        let out = q.apply(&cs, &text);
        assert!(out.is_empty() || out.iter().all(|o| matches!(o, Outcome::Revised { .. })));
        let r = q.regions().first().unwrap();
        assert_eq!(r.id, id);
        assert!(r.from == 0); // inclusive: the prefix joined
    }

    #[test]
    fn full_rewrite_auto_clears_the_region() {
        let mut q = Quarantine::new();
        q.record_paste(0, PASTE.chars().count(), PASTE).unwrap();
        // Replace the whole region with unrelated text.
        let cs = ChangeSet::single(Change {
            from: 0,
            to: PASTE.chars().count(),
            insert: "A completely different sentence about unrelated topics here.".into(),
        });
        let out = q.apply(
            &cs,
            "A completely different sentence about unrelated topics here.",
        );
        assert!(
            out.iter()
                .any(|o| matches!(o, Outcome::Claimed { deleted: false, .. }))
        );
        assert!(q.regions().is_empty(), "claimed region should be removed");
    }

    #[test]
    fn deleting_the_whole_region_is_claimed() {
        let mut q = Quarantine::new();
        q.record_paste(0, PASTE.chars().count(), PASTE).unwrap();
        let cs = ChangeSet::single(Change {
            from: 0,
            to: PASTE.chars().count(),
            insert: String::new(),
        });
        let out = q.apply(&cs, "");
        assert!(
            out.iter()
                .any(|o| matches!(o, Outcome::Claimed { deleted: true, .. }))
        );
        assert!(q.regions().is_empty());
    }

    #[test]
    fn paste_at_trailing_edge_does_not_merge_regions() {
        // Regression: pasting right at an existing region's trailing edge must
        // not absorb the new text into the old region (which would tie it to the
        // wrong original and let it escape when the old block is rewritten).
        let mut q = Quarantine::new();
        let len = PASTE.chars().count();
        q.record_paste(0, len, PASTE).unwrap();
        // Insert a second block exactly at the first region's end.
        let cs = ChangeSet::single(Change {
            from: len,
            to: len,
            insert: PASTE.into(),
        });
        let combined = format!("{PASTE}{PASTE}");
        q.apply(&cs, &combined);
        // First region's trailing edge stayed put (did not swallow the paste).
        let r = q.regions().first().unwrap();
        assert_eq!((r.from, r.to), (0, len));
    }

    fn saved() -> Region {
        Region {
            id: "s1-q1".into(),
            from: 0,
            to: PASTE.chars().count(),
            original: PASTE.into(),
            survival: 1.0,
        }
    }

    #[test]
    fn resume_relocates_a_region_after_an_outside_edit() {
        let mut q = Quarantine::new();
        // Non-ASCII before the paste: offsets are chars, not bytes.
        let text = format!("Übërschrift — éé.\n\n{PASTE}\n\nMore of my own words.");
        assert!(q.resume(vec![saved()], &text, false).is_empty());
        let r = &q.regions()[0];
        let slice: String = text.chars().skip(r.from).take(r.to - r.from).collect();
        assert_eq!(slice, PASTE);
    }

    #[test]
    fn resume_finds_a_partly_edited_region() {
        let words: Vec<&str> = PASTE.split(' ').collect();
        let edited = format!("{} indeed {}", words[..6].join(" "), words[6..].join(" "));
        let text = format!("My own opening paragraph, written elsewhere. {edited} And an end.");
        let mut q = Quarantine::new();
        assert!(q.resume(vec![saved()], &text, false).is_empty());
        let r = &q.regions()[0];
        let slice: String = text.chars().skip(r.from).take(r.to - r.from).collect();
        assert!(edited.starts_with(&slice[..20]), "{slice}");
        assert!(!slice.contains("opening") && !slice.contains("And an end"));
    }

    #[test]
    fn resume_is_not_fooled_by_word_padding() {
        // Padding every word leaves no trigram to search for.
        let padded = PASTE.split_whitespace().collect::<Vec<_>>().join(" and ");
        let mut q = Quarantine::new();
        let mut r = saved();
        r.to = padded.chars().count();
        assert!(q.resume(vec![r], &format!("{padded}."), false).is_empty());
        assert_eq!(q.regions().len(), 1);
    }

    #[test]
    fn resume_reports_a_region_that_is_gone() {
        let mut q = Quarantine::new();
        let out = q.resume(vec![saved()], "Nothing borrowed remains here.", false);
        assert!(matches!(out[..], [Outcome::Claimed { .. }]), "{out:?}");
        assert!(q.regions().is_empty());
        // Stale offsets must never index past a shorter document.
        assert_eq!(q.resume(vec![saved()], "", true).len(), 1);
    }

    #[test]
    fn small_paste_is_not_quarantined() {
        let mut q = Quarantine::new();
        assert!(q.record_paste(0, 5, "short").is_none());
        assert!(q.regions().is_empty());
    }
}
