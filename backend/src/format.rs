//! How the employer wants the candidate to respond. Apply the same rules to
//! previously scored jobs, new drafts, and files made available for submission.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ApplicationFormat {
    Letter,
    ShortAnswer,
    CvOnly,
}

static SHORT_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:in (?:ein paar|wenigen|einigen) sätzen|(?:ein paar|wenige) sätze (?:zu|über|dazu)|",
        r"(?:ergänzt um|plus|und|schick uns|sende uns) (?:eine )?kurze (?:antwort|nachricht)|",
        r"in a few sentences|a few sentences (?:on|about|explaining|describing)|",
        r"(?:include|add|plus|and) (?:a )?short (?:answer|response|note))\b"
    ))
    .unwrap()
});

static CV_ONLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:(?:nur|ausschließlich|lediglich) (?:(?:dein|ihr|ein)(?:en)? )?(?:lebenslauf|cv)|",
        r"(?:lebenslauf|cv) (?:allein )?(?:genügt|reicht(?: aus)?|ist ausreichend)|",
        r"(?:bitte kein|ohne) (?:klassisches )?(?:anschreiben|motivationsschreiben)|",
        r"kein (?:klassisches )?anschreiben (?:erwünscht|mitsenden|einreichen|nötig|erforderlich|notwendig)|",
        r"(?:klassisches )?anschreiben (?:ist (?:nicht (?:nötig|erforderlich|notwendig)|unnötig)|brauchst du nicht)|",
        r"no cover letter (?:is )?(?:needed|required|necessary|accepted)|",
        r"(?:a )?cover letter is not (?:needed|required|necessary|accepted)|",
        r"(?:just|only) (?:your |a )?(?:cv|résumé|resume)|",
        r"(?:cv|résumé|resume) (?:only|is (?:enough|sufficient))|",
        r"(?:do not (?:send|include|attach)|without) (?:a )?cover letter)\b"
    ))
    .unwrap()
});

pub fn detect(description: &str) -> ApplicationFormat {
    let text = description.split_whitespace().collect::<Vec<_>>().join(" ");
    // A CV may be sufficient as an attachment, with a separate answer in the form.
    if sentence_range(&text).is_some() || SHORT_PROMPT.is_match(&text) {
        ApplicationFormat::ShortAnswer
    } else if CV_ONLY.is_match(&text) {
        ApplicationFormat::CvOnly
    } else {
        ApplicationFormat::Letter
    }
}

static SENTENCES: LazyLock<Regex> = LazyLock::new(|| {
    let number = r"(\d{1,2}|ein(?:en|em)?|zwei|drei|vier|fünf|sechs|sieben|acht|neun|zehn|one|two|three|four|five|six|seven|eight|nine|ten)";
    Regex::new(&format!(
        r"(?i)\b(?:(höchstens|maximal|max\.?|bis zu|up to|at most|no more than)\s+)?{number}(?:\s*(?:bis|to|und|and|[-–—])\s*{number})?\s+(?:sätzen?|satz|sentences?)\b"
    )).unwrap()
});

fn count_word(word: &str) -> Option<usize> {
    let word = word.to_lowercase();
    match word.as_str() {
        "ein" | "einen" | "einem" | "one" => Some(1),
        "zwei" | "two" => Some(2),
        "drei" | "three" => Some(3),
        "vier" | "four" => Some(4),
        "fünf" | "five" => Some(5),
        "sechs" | "six" => Some(6),
        "sieben" | "seven" => Some(7),
        "acht" | "eight" => Some(8),
        "neun" | "nine" => Some(9),
        "zehn" | "ten" => Some(10),
        _ => word.parse().ok(),
    }
}

pub fn sentence_range(description: &str) -> Option<(usize, usize)> {
    // "Ein Satz" can also mean a set of tools, or an example sentence.
    // Require a prompt for the ambiguous singular form in longer text.
    let caps = SENTENCES.captures_iter(description).find(|caps| {
        let phrase = caps.get(0).unwrap();
        if count_word(&caps[2]) != Some(1) || caps.get(3).is_some() || phrase.start() == 0 {
            return true;
        }
        let before = description[..phrase.start()].trim_end().to_lowercase();
        before.ends_with(" in")
            || before == "in"
            || before.ends_with(':')
            || before.ends_with("write")
            || before.ends_with("schreibe")
            || before.ends_with("schreib")
    })?;
    let first = count_word(&caps[2])?;
    let low = if caps.get(1).is_some() { 1 } else { first };
    let high = caps.get(3).and_then(|m| count_word(m.as_str())).unwrap_or(first);
    (low > 0 && low <= high).then_some((low, high))
}

const TRAILING_QUOTES: [char; 7] = ['"', '”', '“', '»', '«', ')', '’'];
const ABBREVIATIONS: &[&str] = &[
    "ca.", "z.", "b.", "z.b.", "u.", "a.", "u.a.", "bzw.", "inkl.", "dr.", "prof.", "m.sc.", "b.sc.", "e.g.",
    "i.e.", "mr.", "ms.", "approx.",
];

fn sentence_count(text: &str) -> usize {
    let mut count = 0;
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let end = word.trim_end_matches(TRAILING_QUOTES);
        // Dots inside C#/.NET, versions and URLs do not end a sentence.
        if !end.ends_with(['.', '!', '?', '…']) {
            continue;
        }
        if words.peek().is_some() && ABBREVIATIONS.contains(&end.to_lowercase().as_str()) {
            continue;
        }
        count += 1;
    }
    count
}

// Switching a measured improvement from "from A to B" to "A instead of B"
// reverses its meaning. Ask for explicit chronological order in new drafts.
static AMBIGUOUS_COMPARISON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b\d+(?:[.,]\d+)?\s*(?:%|\p{L}+\.?)?\s+(?:statt|anstatt|instead of)\s+(?:(?:ca\.|rund|etwa|about|approximately)\s+)?\d").unwrap()
});

/// Local repetitions and ambiguous comparisons reviewers often overlook.
/// Apply editorial advice only to new drafts. Never invalidate a saved
/// application merely because the writing guidance changed.
pub fn check_phrasing(text: &str) -> Result<(), String> {
    if AMBIGUOUS_COMPARISON.is_match(text) {
        return Err("Check both quantities against masterCv. For a change use 'von [before] auf [after]' or 'from [before] to [after]' with the original units. For other comparisons label both figures explicitly.".into());
    }
    let lower = text.to_lowercase();
    let words: Vec<_> = lower.split_whitespace().collect();
    let roles = words
        .windows(2)
        .map(|w| (w[0], w[1]))
        .chain(words.windows(3).filter(|w| w[1] == "als").map(|w| (w[2], w[0])));
    for (role, verb) in roles {
        let noun = role.strip_suffix("in").unwrap_or(role);
        let Some(stem) = noun.strip_suffix("er") else {
            continue;
        };
        let Some(action) = verb.strip_suffix("te") else {
            continue;
        };
        // German verbs ending in -eln drop the e in the agent noun.
        if action.len() >= 5
            && (stem.ends_with(action)
                || action
                    .strip_suffix("el")
                    .is_some_and(|base| stem.ends_with(&format!("{base}l"))))
        {
            return Err(format!(
                "Avoid repeating the same root in '{role}' and '{verb}'. Use one concrete action verb. Preserve a leading contribution with 'federführend' where supported."
            ));
        }
    }
    for (i, pair) in words.windows(2).enumerate() {
        if !matches!(pair[0], "pro" | "je" | "per") {
            continue;
        }
        let unit = pair[1].trim_end_matches(['.', ',', ':', ';']);
        if unit.len() < 4 {
            continue;
        }
        let prefix = &words[i.saturating_sub(10)..i];
        if prefix
            .windows(2)
            .rev()
            .take_while(|w| !w[1].ends_with(['.', ',', '!', '?']))
            .any(|w| {
                matches!(w[0], "eines" | "einer" | "einen" | "einem")
                    && w[1]
                        .rsplit('-')
                        .next()
                        .is_some_and(|noun| noun == unit || noun.strip_suffix('s') == Some(unit))
            })
        {
            return Err(format!(
                "State the unit '{unit}' only once in this clause. Start with the task and use a simple verb."
            ));
        }
    }
    Ok(())
}

pub fn validate_answer(description: &str, text: &str) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.contains(['\n', '\r']) || !text.chars().any(char::is_alphabetic) {
        return Err("Supply a single non-empty paragraph with no line breaks.".into());
    }
    let lower = text.to_lowercase();
    if [
        "sehr geehrte",
        "guten tag ",
        "liebes team",
        "dear ",
        "mit freundlichen grüßen",
        "kind regards",
    ]
    .iter()
    .any(|phrase| lower.starts_with(phrase))
    {
        return Err("Supply only the answer without a greeting or sign-off.".into());
    }
    if !text
        .trim_end_matches(TRAILING_QUOTES)
        .ends_with(['.', '!', '?', '…'])
    {
        return Err("Finish the last sentence of the answer with punctuation.".into());
    }
    if let Some((min, max)) = sentence_range(description) {
        let count = sentence_count(text);
        if !(min..=max).contains(&count) {
            return Err(format!(
                "The posting requests {min} to {max} sentences. Your answer has {count}. Revise and save again."
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const POST: &str =
        "Bitte kein Anschreiben. Dein Lebenslauf reicht, ergänzt um 3 bis 5 Sätze zu einem Projekt.";

    #[test]
    fn short_response_takes_precedence_over_cv() {
        assert_eq!(detect(POST), ApplicationFormat::ShortAnswer);
        assert_eq!(sentence_range(POST), Some((3, 5)));
        assert_eq!(sentence_range("in drei bis fünf Sätzen"), Some((3, 5)));
        assert_eq!(sentence_range("up to four sentences"), Some((1, 4)));
        assert_eq!(sentence_range("2–3 sentences"), Some((2, 3)));
        assert_eq!(sentence_range("between 3 and 5 sentences"), Some((3, 5)));
        assert_eq!(sentence_range("Erkläre in einem Satz, warum."), Some((1, 1)));
        assert_eq!(
            detect("Send a CV and a short note about your project."),
            ApplicationFormat::ShortAnswer
        );
    }

    #[test]
    fn restricted_packages_need_an_explicit_signal() {
        assert_eq!(
            detect("Bitte nur deinen Lebenslauf hochladen."),
            ApplicationFormat::CvOnly
        );
        assert_eq!(detect("Please send your CV only."), ApplicationFormat::CvOnly);
        assert_eq!(detect("No cover letter required."), ApplicationFormat::CvOnly);
        assert_eq!(
            detect("Ein Anschreiben ist nicht notwendig."),
            ApplicationFormat::CvOnly
        );
        assert_eq!(
            detect("Ein Anschreiben ist erforderlich."),
            ApplicationFormat::Letter
        );
        assert_eq!(
            detect("Du erhältst einen Satz Werkzeug."),
            ApplicationFormat::Letter
        );
        assert_eq!(
            detect("Cover letter optional. 3 to 5 years of practice."),
            ApplicationFormat::Letter
        );
        assert_eq!(
            detect("Bitte Lebenslauf und Anschreiben beifügen."),
            ApplicationFormat::Letter
        );
    }

    #[test]
    fn measured_changes_use_explicit_direction() {
        assert!(check_phrasing("Aufwand: ca. 2 Stunden statt ca. 15 Minuten.").is_err());
        assert!(check_phrasing("Used 5% instead of 10%.").is_err());
        assert!(check_phrasing("Der Aufwand sank von ca. 2 Stunden auf ca. 15 Minuten.").is_ok());
        assert!(check_phrasing("Der Termin fand 2025 statt.").is_ok());
    }

    #[test]
    fn avoid_local_repetition_without_banning_repeated_technical_terms() {
        assert!(check_phrasing("Als Hauptentwickler entwickelte ich das Tool.").is_err());
        assert!(check_phrasing("Entwickelte als Hauptentwickler ein Tool.").is_err());
        assert!(check_phrasing("Entwickelte als Werkstudent ein Tool.").is_ok());
        assert!(check_phrasing("Die Erstellung eines Berichts dauerte drei Stunden pro Bericht.").is_err());
        assert!(check_phrasing("Für einen Statusbericht war eine Stunde Arbeit nötig. Danach blieben 15 Minuten pro Statusbericht.").is_ok());
        assert!(check_phrasing("Als Werkstudent entwickelte ich ein Tool.").is_ok());
    }

    #[test]
    fn short_response_counts_complete_sentences() {
        let answer =
            "Ich nutzte C#/.NET 8.0. Ich prüfte z. B. die XML-Daten. Ein Import dauerte ca. 15 Minuten.";
        assert!(validate_answer(POST, answer).is_ok());
        assert!(validate_answer(POST, "Ich nutzte .NET. Es dauerte ca. 15 Minuten.").is_err());
        assert!(validate_answer(POST, "One. Two. Three. Four. Five. Six.").is_err());
        assert!(validate_answer(POST, "One.\nTwo. Three.").is_err());
        assert!(validate_answer(POST, "Dear team, one. Two. Three.").is_err());
    }
}
