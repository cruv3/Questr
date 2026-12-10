// Cover letter. Data comes from data.json (see src/documents/mod.rs).
//
// German letters follow DIN 5008, form B: margins 25 mm left and 20 mm
// right, letterhead in the top 45 mm, the address field 45 mm high below
// it (fits a window envelope), the subject two blank lines below that, two
// blank lines to the salutation, one blank line between paragraphs, and
// three blank lines for the signature.
//
// Other languages use the block format of English business letters: the
// same letterhead, then date, recipient, subject, salutation and body, each
// separated by one blank line, the same blank lines between paragraphs and
// room for a signature.
//
// The user's handwritten signature, if they drew one in Questr, sits in the
// blank lines above the typed name (`input.signature`, /signature.png).
//
// Every vertical distance is a whole number of lines, so the page keeps one
// rhythm.

#let input = json("data.json")
#let d = input.data
#let c = d.sender_contact
#let din = lower(d.language).starts-with("de")

// 10.5 pt Inter reads like 11 to 12 pt of narrower fonts.
#let size = 10.5pt
// One line: the distance from baseline to baseline.
#let line-height = 1.3 * size
// The gap a paragraph break leaves, so that it reads as one blank line.
#let blank = line-height

// The same colours as the CV.
#let accent = rgb("#315b7c")
#let ink = rgb("#202124")
#let soft = rgb("#62676d")
#let some(items) = items.filter(x => x != none and x != "")

#set document(title: d.subject, author: d.sender_name)
#set page(paper: "a4", margin: (top: 15mm, bottom: 20mm, left: 25mm, right: 20mm))
#set text(font: ("Inter", "Liberation Sans", "Libertinus Serif"), size: size, fill: ink, lang: d.language, hyphenate: false)
// Typst measures lines from the top of capitals to the baseline; the
// leading fills up to the full line height.
#set par(justify: false, leading: line-height - 0.72em, spacing: line-height - 0.72em)

// Breaks that keep the rhythm: `lines(n)` leaves n blank lines between two
// paragraphs.
#let lines(n) = v(n * line-height, weak: false)

// ---------------------------------------------------------------- letterhead

// The top 45 mm of the page; the content sits on the line at its bottom.
#block(height: 30mm, width: 100%, below: 0pt)[
  #align(bottom)[
    // The same letterhead as the CV: name, then one line of contact data.
    #text(size: 25pt, weight: "semibold", fill: accent)[#d.sender_name]
    #v(4pt)
    #set par(leading: 0.45em)
    #text(size: 9.5pt, fill: soft)[
      #(some((c.address, c.phone, c.email)) + c.links.map(l => l.replace(regex("^https?://(www\\.)?"), "").trim("/", at: end))).join([#h(0.45em)·#h(0.45em)])
    ]
    #v(4mm)
  ]
]

#let recipient = some((d.recipient.company, d.recipient.contact, ..d.recipient.address))

// ---------------------------------------------------------------- German: DIN 5008

#if din [
  // Address field, 45 mm: 17.7 mm for the return line, then the address.
  #block(height: 45mm, width: 100%, above: 0pt, below: 0pt)[
    #grid(
      columns: (85mm, 1fr),
      [
        #v(17.7mm - 2 * line-height)
        // The return line only makes sense with a postal address.
        #if c.address != none and c.address.match(regex("\\d")) != none [
          #text(size: 7pt, fill: soft)[#underline[#d.sender_name · #c.address]]
        ]
        #v(1fr)
      ],
      [],
    )
    #place(top + left, dy: 17.7mm)[
      #recipient.join(linebreak())
    ]
    #place(bottom + right)[#d.date_line]
  ]
  #lines(2)
  #text(weight: "semibold")[#d.subject]
  #lines(2)
  #d.salutation
  #lines(1)
] else [
  #v(blank * 2)
  #d.date_line
  #lines(1)
  #recipient.join(linebreak())
  #lines(1)
  #text(weight: "semibold")[#d.subject]
  #lines(1)
  #d.salutation
  #lines(1)
]

// ---------------------------------------------------------------- body

#for (i, p) in d.paragraphs.enumerate() {
  if i > 0 { lines(1) }
  p
}

#lines(1)
#d.closing
#lines(3)
// The signature fills the three blank lines, a little larger than them so
// it looks handwritten, never wider than a third of the line.
#if input.signature {
  let h = 3 * line-height + 6pt
  context {
    let natural = measure(image("/signature.png", height: h)).width
    let sig = if natural > 62mm { image("/signature.png", width: 62mm) } else { image("/signature.png", height: h) }
    let real = measure(sig).height
    place(left, dy: -real - 0.15 * line-height, sig)
  }
}
#d.sender_name
