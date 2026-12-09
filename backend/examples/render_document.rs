//! Renders a document from its JSON data, for working on the templates in
//! `templates/`:
//!
//! ```sh
//! cargo run --example render_document -- cover_letter letter.json letter.pdf
//! ```

use questr::documents::{self, DocumentKind};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, input, output] = args.as_slice() else {
        eprintln!("usage: render_document <cover_letter|cv> <data.json> <out.pdf>");
        std::process::exit(2);
    };
    let kind = DocumentKind::parse(kind).expect("the kind is cover_letter or cv");
    let data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(input).expect("cannot read the data"))
            .expect("the data is not JSON");
    let data = documents::parse(kind, &data).unwrap_or_else(|e| panic!("{e}"));
    let rendered = documents::render(kind, &data).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(output, rendered.pdf).expect("cannot write the PDF");
    println!(
        "{} page(s), the last {:.0}% full",
        rendered.pages,
        rendered.last_page_fill * 100.0
    );
}
