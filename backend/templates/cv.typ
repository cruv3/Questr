// CV. Data comes from data.json (see src/documents/mod.rs).
//
// German CVs ("tabellarischer Lebenslauf"): a label column on the left and
// the content on the right, newest first, the same grid in every section,
// and place, date and signature at the end when the user has a signature.
//
// English CVs and résumés: one column, the dates right-aligned on the title
// line, nothing in tables or text boxes, so applicant tracking systems read
// it in order.
//
// Both: the same letterhead as the cover letter, standard section titles,
// order experience, projects, education, skills, languages, other sections
// (education first for career starters, `education_first`);
// at most two pages, the name and page number in the footer when there is
// more than one page. Inter is built into Questr (fonts/).

#let input = json("data.json")
#let d = input.data
#let l = input.labels
#let c = d.contact
#let din = lower(d.language).starts-with("de")

#let accent = rgb("#315b7c")
#let ink = rgb("#202124")
#let soft = rgb("#62676d")
#let rule = rgb("#d8dde2")
#let some(items) = items.filter(x => x != none and x != "")
#let dot = [#h(0.45em)·#h(0.45em)]
#let short(link) = link.replace(regex("^https?://(www\\.)?"), "").trim("/", at: end)
// The label column of a German CV: dates, skill groups, languages.
#let label-col = 29mm
#let gutter = 4mm

#set document(title: d.name, author: d.name)
#set page(
  paper: "a4",
  margin: (top: 18mm, bottom: 18mm, left: 19mm, right: 19mm),
  footer: context {
    let total = counter(page).final().first()
    if total > 1 {
      set text(size: 8.5pt, fill: soft)
      d.name
      h(1fr)
      if din [Seite #counter(page).display() von #total] else [Page #counter(page).display() of #total]
    }
  },
)
#set text(font: ("Inter", "Liberation Sans", "Libertinus Serif"), size: 10pt, fill: ink, lang: d.language, hyphenate: false)
#set strong(delta: 200)
#set par(justify: false, leading: if input.compact { 0.39em } else { 0.5em }, spacing: 0.6em)
#set list(indent: 0pt, body-indent: 0.55em, spacing: if input.compact { 0.22em } else { 0.35em }, marker: text(fill: accent)[•])

// ---------------------------------------------------------------- parts

#let section(title) = block(above: if input.compact { 9pt } else { 13pt }, below: 5pt, sticky: true)[
  #text(size: 11pt, weight: "semibold", fill: accent, tracking: 0.04em, upper(title))
  #v(-0.5em)
  #line(length: 100%, stroke: 0.5pt + rule)
]

// The dash never breaks: a range stays on one line.
#let dates(e) = { let r = some((e.start, e.end)); if r.len() > 0 { box(r.join[~–~]) } }

#let where(e) = some((e.organization, e.location)).join(dot)

#let bullets(e) = if e.bullets.len() > 0 {
  v(0.1em)
  list(..e.bullets)
}

// German: one row of the grid, the label on the left.
#let row(label, body, below: 0.6em) = block(below: below, grid(
  columns: (label-col, 1fr),
  column-gutter: gutter,
  text(size: 9pt, fill: soft)[#label],
  body,
))

#let entry-de(e) = block(breakable: false, below: 0.8em, row(dates(e), below: 0em)[
  *#e.title* \
  #if where(e) != none [#text(fill: soft)[#where(e)]]
  #bullets(e)
])

// English: title and dates on one line, the organisation below.
#let entry-en(e) = block(breakable: false, below: 0.8em)[
  *#e.title* #h(1fr) #text(fill: soft)[#dates(e)] \
  #if where(e) != none [#text(fill: soft)[#where(e)]]
  #bullets(e)
]

#let entry(e) = if din { entry-de(e) } else { entry-en(e) }

// A named group, for skills. German: the name in the label column.
#let group(name, body) = if din { row(name, body) } else {
  block(below: 0.6em)[#if name != "" [*#name:* ]#body]
}

// "Deutsch – Muttersprache": German puts the language in the label column.
#let language(s) = {
  let parts = s.split(regex("\\s+[–—-]\\s+"))
  if parts.len() >= 2 { (parts.first(), parts.slice(1).join(" – ")) } else { ("", s) }
}

#let other-section(s) = {
  section(s.title)
  for e in s.entries { entry(e) }
  if s.items.len() > 0 {
    if din { row("", list(..s.items)) } else { list(..s.items) }
  }
}

// ---------------------------------------------------------------- letterhead

#block(width: 100%, below: 0pt)[
  #text(size: 25pt, weight: "semibold", fill: accent)[#d.name]
  #if d.headline != none [
    #v(2pt)
    #text(size: 12pt, weight: "medium")[#d.headline]
  ]
  #v(4pt)
  #set par(leading: 0.45em)
  #text(size: 9.5pt, fill: soft)[
    #some((c.address, c.phone, c.email)).join(dot)
    #if c.links.len() > 0 {
      linebreak()
      c.links.map(url => {
        let label = short(url)
        let href = "https://" + label
        link(href, if label.len() < 45 { box(label) } else { label })
      }).join(dot)
    }
  ]
]

// ---------------------------------------------------------------- sections

#let is-projects(s) = lower(s.title).contains(regex("projekt|project"))

#if d.summary != none {
  section(l.summary)
  d.summary
}

#let experience() = if d.experience.len() > 0 {
  section(l.experience)
  for e in d.experience { entry(e) }
}

#let education() = if d.education.len() > 0 {
  section(l.education)
  for e in d.education { entry(e) }
}

// Career starters lead with their degree; everyone else with their work.
// Projects always follow the experience.
#if d.education_first { education() }
#experience()
#for s in d.sections.filter(is-projects) { other-section(s) }
#if not d.education_first { education() }

#if d.skills.len() > 0 {
  section(l.skills)
  for g in d.skills { group(g.name, g.items.join(", ")) }
}

#if d.languages.len() > 0 {
  section(l.languages)
  if din {
    for s in d.languages {
      let (name, level) = language(s)
      row(name, level, below: 0.6em)
    }
  } else { d.languages.join(dot) }
}

#for s in d.sections.filter(s => not is-projects(s)) { other-section(s) }

// ---------------------------------------------------------------- German: place, date, signature

// "Ort, Datum" and the signature, as German CVs end, but only with the
// user's handwritten signature: a date line on its own only adds noise.
#if din and input.signature {
  let months = ("Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember")
  let today = datetime.today()
  let city = if c.address != none { c.address.split(",").first().trim() } else { none }
  let date = [#today.day(). #months.at(today.month() - 1) #today.year()]
  // Side by side, so the block costs about two lines: a full one-page CV
  // stays on one page.
  block(above: 1.2em, breakable: false, grid(
    columns: (auto, auto),
    column-gutter: 8mm,
    align: bottom,
    text(fill: soft)[#if city != none and city != "" [#city, #date] else [#date]],
    context {
      let natural = measure(image("/signature.png", height: 11mm)).width
      if natural > 50mm { image("/signature.png", width: 50mm) } else { image("/signature.png", height: 11mm) }
    },
  ))
}
