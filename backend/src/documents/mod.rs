//! Cover letters and CVs: the structured data an agent writes, and the PDF
//! the backend renders from it with Typst.

mod render;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use render::{Rendered, render};

#[derive(Serialize, Deserialize, TS, JsonSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DocumentKind {
    CoverLetter,
    Cv,
}

impl DocumentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CoverLetter => "cover_letter",
            Self::Cv => "cv",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "cover_letter" => Some(Self::CoverLetter),
            "cv" => Some(Self::Cv),
            _ => None,
        }
    }

    /// Pages a good document of this kind fits on.
    pub fn max_pages(self) -> usize {
        match self {
            Self::CoverLetter => 1,
            Self::Cv => 2,
        }
    }
}

/// Contact details printed in the header.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Contact {
    pub email: Option<String>,
    pub phone: Option<String>,
    /// City or full postal address.
    pub address: Option<String>,
    /// Website, LinkedIn, GitHub and similar, as plain URLs or short forms.
    pub links: Vec<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Recipient {
    pub company: String,
    /// The contact person, if the posting names one.
    #[serde(default)]
    pub contact: Option<String>,
    /// Postal address lines, if known.
    #[serde(default)]
    pub address: Vec<String>,
}

/// A cover letter. All text is plain text, not Markdown.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CoverLetter {
    /// Language of the letter as an ISO 639-1 code, for example "de" or "en".
    pub language: String,
    /// The applicant's full name.
    pub sender_name: String,
    #[serde(default)]
    pub sender_contact: Contact,
    pub recipient: Recipient,
    /// The date line as it should appear: "Berlin, 8. Dezember 2026" in
    /// German, the date only in English ("8 December 2026").
    pub date_line: String,
    /// Subject line, for example "Application as Senior Backend Engineer".
    pub subject: String,
    /// With its comma: "Dear Ms Smith," or "Sehr geehrte Damen und Herren,".
    pub salutation: String,
    /// The body, one string per paragraph.
    pub paragraphs: Vec<String>,
    /// With the language's punctuation: "Kind regards," in English, "Mit
    /// freundlichen Grüßen" (no comma) in German. The sender's name follows
    /// on its own.
    pub closing: String,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CvEntry {
    /// Job title, or degree for education.
    pub title: String,
    /// Company, or school for education.
    pub organization: String,
    #[serde(default)]
    pub location: Option<String>,
    /// For example "03/2021".
    #[serde(default)]
    pub start: Option<String>,
    /// For example "today" in the CV's language, or "12/2023".
    #[serde(default)]
    pub end: Option<String>,
    /// Achievements and tasks, one short line each.
    #[serde(default)]
    pub bullets: Vec<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CvGroup {
    /// For example "Languages" or "Cloud". Leave empty for a plain list.
    #[serde(default)]
    pub name: String,
    pub items: Vec<String>,
}

/// Any other section, for example certificates or projects.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CvSection {
    pub title: String,
    #[serde(default)]
    pub entries: Vec<CvEntry>,
    #[serde(default)]
    pub items: Vec<String>,
}

/// A CV, tailored to one job or general. All text is plain text, not
/// Markdown.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Cv {
    /// Language of the CV as an ISO 639-1 code. Section titles follow it
    /// ("de" and "en" are built in; other languages get English titles).
    pub language: String,
    pub name: String,
    /// One line under the name, for example "Backend Engineer · Rust, Go".
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub contact: Contact,
    /// One or two short sentences. Name the most relevant work and its
    /// context. Keep quantified outcomes in experience, grades in education.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub experience: Vec<CvEntry>,
    #[serde(default)]
    pub education: Vec<CvEntry>,
    /// Put education first only if there is no relevant work experience.
    #[serde(default)]
    pub education_first: bool,
    #[serde(default)]
    pub skills: Vec<CvGroup>,
    /// For example "German (native)", "English (C1)".
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub sections: Vec<CvSection>,
}

/// What to tell the agent that saved a document about its length, or
/// `None` when it is fine.
pub fn length_advice(rendered: &Rendered) -> Option<String> {
    let pages = rendered.pages;
    let fill = (rendered.last_page_fill * 100.0).round() as u32;
    if pages > 1 && fill < 40 {
        return Some(format!(
            "The last page is only {fill}% full. Fit the CV on {} page(s). Remove repeated results, shorten the summary and trim lower-priority bullets. Keep dates and the strongest evidence. Save again.",
            pages - 1
        ));
    }
    None
}

/// A short letter, to check that the templates accept an image.
pub fn sample_letter() -> serde_json::Value {
    serde_json::json!({
        "language": "de",
        "sender_name": "Alex Example",
        "sender_contact": { "email": "alex@example.com", "phone": null, "address": "Berlin", "links": [] },
        "recipient": { "company": "Example GmbH", "contact": null, "address": [] },
        "date_line": "Berlin, 8. Dezember 2026",
        "subject": "Bewerbung",
        "salutation": "Sehr geehrte Damen und Herren,",
        "paragraphs": ["Text."],
        "closing": "Mit freundlichen Grüßen"
    })
}

/// Parses an agent's document data, with an error message the agent can act on.
pub fn parse(kind: DocumentKind, data: &serde_json::Value) -> Result<serde_json::Value, String> {
    // Round-trip through the typed struct: rejects unknown fields and fills
    // in defaults, so the template always sees complete data.
    match kind {
        DocumentKind::CoverLetter => {
            let letter = serde_json::from_value::<CoverLetter>(data.clone())
                .map_err(|e| format!("Invalid cover letter data: {e}"))?;
            for (field, value) in [
                ("language", &letter.language),
                ("sender_name", &letter.sender_name),
                ("recipient.company", &letter.recipient.company),
                ("date_line", &letter.date_line),
                ("subject", &letter.subject),
                ("salutation", &letter.salutation),
                ("closing", &letter.closing),
            ] {
                if value.trim().is_empty() {
                    return Err(format!("Fill in {field} before saving the letter."));
                }
            }
            if letter.paragraphs.is_empty() || letter.paragraphs.iter().any(|p| p.trim().is_empty()) {
                return Err("Supply the letter body as non-empty paragraphs.".into());
            }
            for paragraph in &letter.paragraphs {
                crate::format::check_phrasing(paragraph)?;
            }
            serde_json::to_value(letter)
        }
        DocumentKind::Cv => {
            let cv =
                serde_json::from_value::<Cv>(data.clone()).map_err(|e| format!("Invalid CV data: {e}"))?;
            if cv.name.trim().is_empty() || cv.language.trim().is_empty() {
                return Err("Fill in the applicant's name and CV language.".into());
            }
            let has_entry = |entry: &CvEntry| !entry.title.trim().is_empty();
            if !cv.experience.iter().chain(&cv.education).any(has_entry)
                && !cv
                    .sections
                    .iter()
                    .any(|s| s.entries.iter().any(has_entry) || s.items.iter().any(|i| !i.trim().is_empty()))
            {
                return Err(
                    "Include experience, education or a substantive section such as projects from masterCv."
                        .into(),
                );
            }
            for line in cv
                .summary
                .iter()
                .chain(cv.experience.iter().flat_map(|e| &e.bullets))
            {
                crate::format::check_phrasing(line)?;
            }
            serde_json::to_value(cv)
        }
    }
    .map_err(|e| e.to_string())
}

/// JSON Schema of a document kind, for the MCP tool description.
pub fn schema(kind: DocumentKind) -> serde_json::Value {
    let schema = match kind {
        DocumentKind::CoverLetter => schemars::schema_for!(CoverLetter),
        DocumentKind::Cv => schemars::schema_for!(Cv),
    };
    serde_json::to_value(schema).unwrap_or_default()
}

/// Section titles for the CV template.
pub fn cv_labels(language: &str) -> serde_json::Value {
    let german = language.to_lowercase().starts_with("de");
    if german {
        serde_json::json!({
            "summary": "Profil",
            "experience": "Berufserfahrung",
            "education": "Ausbildung",
            "skills": "Kenntnisse",
            "languages": "Sprachen",
        })
    } else {
        serde_json::json!({
            "summary": "Profile",
            "experience": "Experience",
            "education": "Education",
            "skills": "Skills",
            "languages": "Languages",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn letter() -> serde_json::Value {
        json!({
            "language": "en",
            "sender_name": "Alex Example",
            "sender_contact": { "email": "alex@example.com", "address": "Berlin" },
            "recipient": { "company": "Example GmbH", "address": ["Main Street 1", "10115 Berlin"] },
            "date_line": "Berlin, 8 December 2026",
            "subject": "Application as Backend Engineer",
            "salutation": "Dear hiring team,",
            "paragraphs": ["First paragraph.", "Second paragraph with *stars* and #hash and $math$."],
            "closing": "Kind regards"
        })
    }

    fn cv() -> serde_json::Value {
        json!({
            "language": "de",
            "name": "Alex Example",
            "headline": "Backend Engineer",
            "contact": { "email": "alex@example.com", "links": ["github.com/alex"] },
            "summary": "Builds reliable services.",
            "experience": [{
                "title": "Engineer", "organization": "ACME", "start": "01/2020", "end": "heute",
                "bullets": ["Built things", "Fixed things"]
            }],
            "education": [{ "title": "B.Sc. Informatik", "organization": "TU Berlin" }],
            "skills": [{ "name": "Sprachen", "items": ["Rust", "Go"] }],
            "languages": ["Deutsch (Muttersprache)"],
            "sections": [{ "title": "Zertifikate", "items": ["CKA"] }]
        })
    }

    #[test]
    fn rejects_unknown_fields() {
        let mut data = letter();
        data["signature"] = json!("x");
        let err = parse(DocumentKind::CoverLetter, &data).unwrap_err();
        assert!(err.contains("signature"), "{err}");
    }

    #[test]
    fn renders_a_cover_letter() {
        let data = parse(DocumentKind::CoverLetter, &letter()).unwrap();
        let out = render(DocumentKind::CoverLetter, &data, None).unwrap();
        assert!(out.pdf.starts_with(b"%PDF"));
        assert_eq!(out.pages, 1);
    }

    /// A 2×1 transparent PNG.
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00,
        0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0xf4, 0x22, 0x7f, 0x8a, 0x00,
        0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x80, 0x02, 0x00, 0x00, 0x09, 0x00,
        0x01, 0xfb, 0x52, 0xb8, 0xa9, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn renders_a_signature() {
        let letter = parse(DocumentKind::CoverLetter, &sample_letter()).unwrap();
        let out = render(DocumentKind::CoverLetter, &letter, Some(TINY_PNG)).unwrap();
        assert_eq!(out.pages, 1);
        let cv = parse(DocumentKind::Cv, &cv()).unwrap();
        let out = render(DocumentKind::Cv, &cv, Some(TINY_PNG)).unwrap();
        assert!(out.pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn renders_a_cv() {
        let data = parse(DocumentKind::Cv, &cv()).unwrap();
        let out = render(DocumentKind::Cv, &data, None).unwrap();
        assert!(out.pdf.starts_with(b"%PDF"));
        assert!(out.pages >= 1);
    }

    #[test]
    fn schema_lists_fields() {
        let schema = schema(DocumentKind::Cv).to_string();
        assert!(schema.contains("experience"));
    }
}
