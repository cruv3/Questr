//! Shared evidence for the score, writing steps and job drawer.

use std::sync::LazyLock;

use regex::Regex;
use ring::digest::{self, SHA256};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::profile::Profile;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RequirementPriority {
    Required,
    Core,
    Bonus,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RequirementFit {
    Direct,
    Related,
    Unknown,
    Conflict,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RequirementMatch {
    /// One task or qualification, quoted exactly. Separate independent requirements.
    pub requirement: String,
    /// Explicit prerequisite, central task, or optional skill.
    pub priority: RequirementPriority,
    /// Direct covers the whole excerpt or an accepted alternative. Partial proof is related.
    pub fit: RequirementFit,
    /// Exact excerpt from masterCv, or an empty string for unknown.
    pub evidence: String,
    /// One short English explanation. For unknown, ask the candidate a specific question.
    pub note: String,
}

// The CV or preferences may change between scoring and writing. Suppress stale
// matches (including old "unknown" verdicts) without keeping another full CV.
pub fn fingerprint(description: &str, profile: &Profile) -> Vec<u8> {
    let mut hash = digest::Context::new(&SHA256);
    for text in [description, &profile.master_cv, &profile.preferences] {
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    hash.finish().as_ref().to_vec()
}

fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// A substring can change the claim (Java in JavaScript, 5 in 15).
fn has_excerpt(source: &str, excerpt: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '#' | '+');
    !excerpt.is_empty()
        && source.match_indices(excerpt).any(|(start, _)| {
            let before = source[..start].chars().next_back();
            let after = source[start + excerpt.len()..].chars().next();
            let starts_inside = before.is_some_and(word) && excerpt.starts_with(word);
            let ends_inside = after.is_some_and(word) && excerpt.ends_with(word);
            !starts_inside && !ends_inside
        })
}

// A model may correctly identify missing evidence in its English explanation
// yet still mark the entire row direct. Catch explicit admissions of a gap,
// without treating "but", a student role or different vocabulary as a gap.
static EVIDENCE_GAP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(?:
            unverified | unconfirmed | unproven | undocumented |
            (?:not|never)\s+(?:[a-z]+ly\s+){0,2}
                (?:shown|stated|confirmed|documented|verified|established|demonstrated|proven|evidenced|listed|mentioned|specified) |
            (?:does|do|did)\s+not\s+(?:[a-z]+ly\s+){0,2}
                (?:show|state|confirm|document|verify|establish|demonstrate|prove|quantify|mention) |
            no\s+(?:(?:direct|explicit|clear)\s+)?(?:evidence|proof) |
            only\s+(?:a\s+)?partial\s+match
        )\b",
    )
    .unwrap()
});

pub fn validate(rows: &[RequirementMatch], description: &str, cv: &str) -> Result<(), String> {
    if !(1..=5).contains(&rows.len()) {
        return Err("Supply 1 to 5 distinct requirements, most important first.".into());
    }
    let posting = flatten(description);
    let cv = flatten(cv);
    let mut seen = std::collections::HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        let label = format!("Requirement {}", i + 1);
        let requirement = flatten(&row.requirement);
        if !has_excerpt(&posting, &requirement) {
            return Err(format!(
                "{label}: copy complete words in one continuous excerpt from get_job.description exactly, without translating it."
            ));
        }
        if !seen.insert(requirement.to_lowercase()) {
            return Err(format!("{label}: remove the duplicate requirement."));
        }
        let evidence = flatten(&row.evidence);
        if matches!(row.fit, RequirementFit::Unknown) {
            if !evidence.is_empty() {
                return Err(format!("{label}: use empty evidence for unknown."));
            }
        } else if !has_excerpt(&cv, &evidence) {
            return Err(format!(
                "{label}: copy complete words in one continuous excerpt from get_profile.masterCv exactly. If none supports this, use fit unknown and empty evidence."
            ));
        }
        if row.note.trim().is_empty() {
            return Err(format!(
                "{label}: explain the fit or ask a specific question in note."
            ));
        }
        if matches!(row.fit, RequirementFit::Direct) && EVIDENCE_GAP.is_match(&row.note) {
            return Err(format!(
                "{label}: the note identifies a gap in a direct match. Keep the uncertainty. Split distinct tasks into separate exact excerpts, use related for partial proof or unknown with empty evidence for missing proof. Reassess the score and retry."
            ));
        }
    }
    Ok(())
}

/// Enforce the score-job bands even when the writer's numerical estimate
/// overlooks its own findings. Missing evidence alone is never a conflict.
pub fn score_limit(rows: &[RequirementMatch]) -> Option<(i64, &'static str)> {
    let required = |row: &RequirementMatch| matches!(row.priority, RequirementPriority::Required);
    if rows
        .iter()
        .any(|r| required(r) && matches!(r.fit, RequirementFit::Conflict))
    {
        return Some((39, "The profile conflicts with a required qualification."));
    }
    if rows
        .iter()
        .any(|r| required(r) && !matches!(r.fit, RequirementFit::Direct))
    {
        return Some((
            84,
            "At least one required qualification still needs verification.",
        ));
    }
    let mut core = rows
        .iter()
        .filter(|r| matches!(r.priority, RequirementPriority::Core))
        .peekable();
    if core.peek().is_some() && !core.any(|r| matches!(r.fit, RequirementFit::Direct)) {
        return Some((84, "The listed core tasks have no complete direct match yet."));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_bands_distinguish_gaps_from_conflicts_and_bonuses() {
        let mut row = RequirementMatch {
            requirement: "Operate a database".into(),
            priority: RequirementPriority::Bonus,
            fit: RequirementFit::Unknown,
            evidence: String::new(),
            note: "Have you done this?".into(),
        };
        let limit = |r: &RequirementMatch| score_limit(std::slice::from_ref(r)).map(|l| l.0);
        assert_eq!(limit(&row), None);
        row.priority = RequirementPriority::Required;
        assert_eq!(limit(&row), Some(84));
        row.fit = RequirementFit::Conflict;
        assert_eq!(limit(&row), Some(39));
        row.priority = RequirementPriority::Core;
        row.fit = RequirementFit::Related;
        assert_eq!(limit(&row), Some(84));
        row.fit = RequirementFit::Direct;
        assert_eq!(limit(&row), None);
    }

    #[test]
    fn partial_proof_cannot_be_saved_as_direct() {
        let posting = "Operate both desktop and web services";
        let cv = "Maintained the desktop client";
        let mut row = RequirementMatch {
            requirement: posting.into(),
            priority: RequirementPriority::Core,
            fit: RequirementFit::Direct,
            evidence: cv.into(),
            note: String::new(),
        };
        for note in [
            "Web service operation is not shown in this example.",
            "The named tools are not explicitly confirmed.",
            "The CV does not quantify remote collaboration.",
            "Production use remains unverified.",
            "Willingness to learn is not separately evidenced.",
            "Adaptability is not independently evidenced.",
        ] {
            row.note = note.into();
            let err = validate(std::slice::from_ref(&row), posting, cv).unwrap_err();
            assert!(err.contains("related"), "{err}");
        }
        row.fit = RequirementFit::Related;
        validate(std::slice::from_ref(&row), posting, cv).unwrap();
        row.fit = RequirementFit::Direct;
        row.requirement = "desktop".into();
        row.note = "The work was part-time but directly involved the desktop client.".into();
        validate(&[row], posting, cv).unwrap();
    }
}
