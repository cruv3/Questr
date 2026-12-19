//! Typst as a library: a minimal in-memory `World` with one template, one
//! data file and the fonts. No Typst process and no files on disk.

use std::sync::{LazyLock, OnceLock};

use typst::diag::{FileError, FileResult, Severity};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontInfo};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;

use super::DocumentKind;

const COVER_LETTER: &str = include_str!("../../templates/cover_letter.typ");
const CV: &str = include_str!("../../templates/cv.typ");

/// The templates' font, built into the binary so a document looks the same
/// on every machine. Inter, SIL Open Font License (fonts/).
const BUNDLED_FONTS: &[&[u8]] = &[
    include_bytes!("../../fonts/Inter-Regular.ttf"),
    include_bytes!("../../fonts/Inter-Italic.ttf"),
    include_bytes!("../../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../fonts/Inter-Bold.ttf"),
];

/// System fonts are added after the built-in ones, as fallbacks.
const SYSTEM_FONT_DIRS: &[&str] = &["/usr/share/fonts", "/usr/local/share/fonts"];

pub struct Rendered {
    pub pdf: Vec<u8>,
    pub pages: usize,
    /// How far down the last page the text goes, from 0 to 1. A second page
    /// with only a few lines on it looks careless.
    pub last_page_fill: f64,
}

/// Text below this distance from the bottom edge is the footer.
const FOOTER_ZONE_PT: f64 = 16.0 / 25.4 * 72.0;

/// The lowest text baseline in a frame and its groups, above `cut`.
fn lowest_text(frame: &typst::layout::Frame, top: f64, cut: f64) -> f64 {
    use typst::layout::FrameItem;
    let mut lowest: f64 = 0.0;
    for (pos, item) in frame.items() {
        let y = top + pos.y.to_pt();
        match item {
            FrameItem::Group(group) => lowest = lowest.max(lowest_text(&group.frame, y, cut)),
            FrameItem::Text(_) if y < cut => lowest = lowest.max(y),
            _ => {}
        }
    }
    lowest
}

/// Renders a document from data already checked by [`super::parse`], with
/// the user's signature (a PNG) if there is one. The error is a short text
/// an agent can act on. Blocking: call it from `spawn_blocking`.
pub fn render(
    kind: DocumentKind,
    data: &serde_json::Value,
    signature: Option<&[u8]>,
) -> Result<Rendered, String> {
    let normal = layout(kind, data, signature, false)?;
    // Try tighter vertical spacing before asking the writer to cut useful content.
    if kind == DocumentKind::Cv && normal.pages > 1 && normal.last_page_fill < 0.52 {
        let compact = layout(kind, data, signature, true)?;
        if compact.pages < normal.pages {
            return Ok(compact);
        }
    }
    Ok(normal)
}

fn layout(
    kind: DocumentKind,
    data: &serde_json::Value,
    signature: Option<&[u8]>,
    compact: bool,
) -> Result<Rendered, String> {
    let template = match kind {
        DocumentKind::CoverLetter if data.get("answer").is_some() => {
            include_str!("../../templates/short_answer.typ")
        }
        DocumentKind::CoverLetter => COVER_LETTER,
        DocumentKind::Cv => CV,
    };
    let language = data.get("language").and_then(|v| v.as_str()).unwrap_or("en");
    let input = serde_json::json!({
        "data": data,
        "compact": compact,
        "labels": super::cv_labels(language),
        "signature": signature.is_some(),
    });
    let world = DocWorld::new(
        template,
        serde_json::to_vec(&input).map_err(|e| e.to_string())?,
        signature.map(|b| Bytes::new(b.to_vec())),
    );

    let result = typst::compile::<PagedDocument>(&world);
    let document = result.output.map_err(|errors| {
        let messages: Vec<String> = errors
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.message.to_string())
            .collect();
        format!("The PDF could not be rendered: {}", messages.join("; "))
    })?;
    let pdf = typst_pdf::pdf(&document, &typst_pdf::PdfOptions::default())
        .map_err(|errors| format!("PDF export failed: {}", errors.len()))?;
    let last_page_fill = document.pages().last().map_or(0.0, |page| {
        let height = page.frame.height().to_pt();
        lowest_text(&page.frame, 0.0, height - FOOTER_ZONE_PT) / height
    });
    Ok(Rendered {
        pages: document.pages().len(),
        pdf,
        last_page_fill,
    })
}

struct DocWorld {
    main: Source,
    data_id: FileId,
    data: Bytes,
    signature_id: FileId,
    signature: Option<Bytes>,
}

impl DocWorld {
    fn new(template: &str, data: Vec<u8>, signature: Option<Bytes>) -> Self {
        let main_id = project_file("/main.typ");
        Self {
            main: Source::new(main_id, template.to_string()),
            data_id: project_file("/data.json"),
            data: Bytes::new(data),
            signature_id: project_file("/signature.png"),
            signature,
        }
    }
}

fn project_file(path: &str) -> FileId {
    let vpath = VirtualPath::new(path).expect("valid path");
    FileId::new(RootedPath::new(VirtualRoot::Project, vpath))
}

impl World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        static LIBRARY: LazyLock<LazyHash<Library>> =
            LazyLock::new(|| LazyHash::new(Library::builder().build()));
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &fonts().book
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.data_id {
            Ok(self.data.clone())
        } else if id == self.signature_id
            && let Some(signature) = &self.signature
        {
            Ok(signature.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        fonts().slots.get(index)?.get()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        // Templates print the date the agent wrote; this only backs `datetime.today()`.
        let (y, m, d) = crate::db::today();
        Datetime::from_ymd(y, m, d)
    }
}

struct Fonts {
    book: LazyHash<FontBook>,
    slots: Vec<FontSlot>,
}

/// A font that is loaded when Typst first uses it.
struct FontSlot {
    source: FontSource,
    index: u32,
    font: OnceLock<Option<Font>>,
}

enum FontSource {
    Embedded(&'static [u8]),
    File(std::path::PathBuf),
}

impl FontSlot {
    fn get(&self) -> Option<Font> {
        self.font
            .get_or_init(|| {
                let bytes = match &self.source {
                    FontSource::Embedded(data) => Bytes::new(*data),
                    FontSource::File(path) => Bytes::new(std::fs::read(path).ok()?),
                };
                Font::new(bytes, self.index)
            })
            .clone()
    }
}

fn fonts() -> &'static Fonts {
    static FONTS: LazyLock<Fonts> = LazyLock::new(load_fonts);
    &FONTS
}

fn load_fonts() -> Fonts {
    let mut book = FontBook::new();
    let mut slots = Vec::new();
    for data in BUNDLED_FONTS.iter().copied().chain(typst_assets::fonts()) {
        for (index, info) in FontInfo::iter(data).enumerate() {
            book.push(info);
            slots.push(FontSlot {
                source: FontSource::Embedded(data),
                index: index as u32,
                font: OnceLock::new(),
            });
        }
    }
    for dir in SYSTEM_FONT_DIRS {
        for path in font_files(std::path::Path::new(dir)) {
            let Ok(data) = std::fs::read(&path) else { continue };
            for (index, info) in FontInfo::iter(&data).enumerate() {
                book.push(info);
                slots.push(FontSlot {
                    source: FontSource::File(path.clone()),
                    index: index as u32,
                    font: OnceLock::new(),
                });
            }
        }
    }
    Fonts {
        book: LazyHash::new(book),
        slots,
    }
}

fn font_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(font_files(&path));
        } else if matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase)
                .as_deref(),
            Some("ttf" | "otf" | "ttc" | "otc")
        ) {
            out.push(path);
        }
    }
    out
}
