// Cover letter. Data comes from data.json (see src/documents/mod.rs).
#let input = json("data.json")
#let d = input.data
#let c = d.sender_contact

#set document(title: d.subject, author: d.sender_name)
#set page(paper: "a4", margin: (top: 2.2cm, bottom: 2.2cm, left: 2.5cm, right: 2.2cm))
#set text(font: ("Liberation Sans", "Libertinus Serif"), size: 10.5pt, lang: d.language)
#set par(justify: false, leading: 0.7em, spacing: 1.1em)

#let accent = rgb("#2f5d8a")
#let join-some(items, sep) = items.filter(x => x != none and x != "").join(sep)

// Sender
#align(right)[
  #text(size: 16pt, weight: "bold", fill: accent)[#d.sender_name] \
  #text(size: 9pt, fill: luma(80))[
    #join-some((c.address, c.phone, c.email), [ · ])
    #if c.links.len() > 0 [ \ #c.links.join([ · ]) ]
  ]
]

#v(1.2cm)

// Recipient
#d.recipient.company
#if d.recipient.contact != none [ \ #d.recipient.contact ]
#for line in d.recipient.address [ \ #line ]

#v(0.8cm)
#align(right)[#d.date_line]
#v(0.4cm)

#text(weight: "bold")[#d.subject]

#v(0.3cm)
#d.salutation

#for p in d.paragraphs [
  #par[#p]
]

#v(0.2cm)
#d.closing

#v(0.9cm)
#d.sender_name
