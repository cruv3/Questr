// CV. Data comes from data.json (see src/documents/mod.rs).
#let input = json("data.json")
#let d = input.data
#let l = input.labels
#let c = d.contact

#set document(title: d.name, author: d.name)
#set page(paper: "a4", margin: (top: 1.8cm, bottom: 1.8cm, x: 2cm))
#set text(font: ("Liberation Sans", "Libertinus Serif"), size: 10pt, lang: d.language)
#set par(justify: false, leading: 0.6em, spacing: 0.8em)

#let accent = rgb("#2f5d8a")
#let join-some(items, sep) = items.filter(x => x != none and x != "").join(sep)

#let section(title) = {
  v(0.5em)
  text(size: 11pt, weight: "bold", fill: accent, upper(title))
  v(-0.6em)
  line(length: 100%, stroke: 0.5pt + accent)
  v(0.1em)
}

#let entry(e) = block(breakable: false, below: 0.9em)[
  #grid(
    columns: (1fr, auto),
    gutter: 0.5em,
    [*#e.title* #if e.organization != "" [ — #e.organization]],
    text(fill: luma(90), join-some((e.start, e.end), [ – ])),
  )
  #if e.location != none { v(-0.5em); text(size: 9pt, fill: luma(90), e.location) }
  #if e.bullets.len() > 0 {
    v(-0.3em)
    list(indent: 0.4em, spacing: 0.45em, ..e.bullets)
  }
]

// Header
#text(size: 22pt, weight: "bold", fill: accent)[#d.name]
#if d.headline != none [ \ #text(size: 11.5pt)[#d.headline] ]
#v(-0.2em)
#text(size: 9pt, fill: luma(80))[
  #join-some((c.address, c.phone, c.email, ..c.links), [ · ])
]

#if d.summary != none {
  section(l.summary)
  par(d.summary)
}

#if d.experience.len() > 0 {
  section(l.experience)
  for e in d.experience { entry(e) }
}

#if d.education.len() > 0 {
  section(l.education)
  for e in d.education { entry(e) }
}

#if d.skills.len() > 0 {
  section(l.skills)
  for g in d.skills {
    if g.name != "" [*#g.name:* #g.items.join(", ") \ ] else [#g.items.join(", ") \ ]
  }
}

#if d.languages.len() > 0 {
  section(l.languages)
  d.languages.join(" · ")
}

#for s in d.sections {
  section(s.title)
  for e in s.entries { entry(e) }
  if s.items.len() > 0 { list(indent: 0.4em, spacing: 0.45em, ..s.items) }
}
