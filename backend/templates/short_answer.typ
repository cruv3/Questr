// Preview only. The application uses the plain answer, never this PDF.
#let d = json("data.json").data
#set page(width: 170mm, height: auto, margin: 12mm)
#set text(font: "Inter", size: 11pt, fill: rgb("#202124"), lang: d.language, hyphenate: false)
#set par(leading: 0.6em)
#d.answer
