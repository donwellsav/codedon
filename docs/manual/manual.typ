#set document(
  title: "codedon Technical Manual",
  author: "codedon contributors",
  keywords: ("codedon", "IDE", "manual", "agent workstation"),
)

#set page(
  paper: "a4",
  margin: (x: 2.0cm, top: 2.4cm, bottom: 2.2cm),
  header: context {
    let n = counter(page).get().first()
    if n > 1 [
      #set text(size: 8pt, fill: luma(115))
      #grid(
        columns: (1fr, auto),
        [codedon — Technical Manual],
        [codedon 0.1.0 · 4 December 2026],
      )
      #v(-4pt)
      #line(length: 100%, stroke: 0.4pt + luma(205))
    ]
  },
  footer: context {
    let n = counter(page).get().first()
    if n > 1 [
      #set text(size: 8pt, fill: luma(115))
      #grid(
        columns: (1fr, auto),
        [Technical reference · not a marketing brochure],
        [#counter(page).display("1")],
      )
    ]
  },
  numbering: "1",
)

#set text(font: ("Segoe UI", "Libertinus Serif"), size: 10pt, lang: "en")
#set par(justify: true, leading: 0.65em)
#set heading(numbering: "1.1.1")
#set figure(numbering: "1")

#show heading.where(level: 1): it => {
  pagebreak()
  v(0.2em)
  block(
    width: 100%,
    fill: rgb("#172033"),
    inset: (x: 14pt, y: 12pt),
    radius: 3pt,
    text(fill: white, size: 20pt, weight: "bold")[
      #if it.numbering != none [#counter(heading).display(it.numbering) ]
      #it.body
    ],
  )
  v(0.7em)
}

#show heading.where(level: 2): it => {
  v(0.7em)
  block(text(size: 13pt, weight: "bold", fill: rgb("#1f3b66"))[
    #if it.numbering != none [#counter(heading).display(it.numbering) ]
    #it.body
  ])
  v(0.2em)
}

#show heading.where(level: 3): it => {
  v(0.5em)
  block(text(size: 11pt, weight: "bold")[
    #if it.numbering != none [#counter(heading).display(it.numbering) ]
    #it.body
  ])
}

#show link: it => text(fill: rgb("#2b5fb3"), it)

#let note(body) = block(
  width: 100%,
  fill: rgb("#edf4ff"),
  inset: (x: 10pt, y: 8pt),
  radius: 3pt,
  stroke: (left: 3pt + rgb("#3f74c9")),
  body,
)

#let warn(body) = block(
  width: 100%,
  fill: rgb("#fff5e6"),
  inset: (x: 10pt, y: 8pt),
  radius: 3pt,
  stroke: (left: 3pt + rgb("#b96a12")),
  body,
)

#let danger(body) = block(
  width: 100%,
  fill: rgb("#fdeeee"),
  inset: (x: 10pt, y: 8pt),
  radius: 3pt,
  stroke: (left: 3pt + rgb("#b03a2e")),
  body,
)

#let key(k) = box(
  inset: (x: 3pt, y: 1pt),
  radius: 2pt,
  fill: luma(236),
  stroke: 0.5pt + luma(195),
  text(size: 8.5pt, font: ("Cascadia Mono", "Consolas"), k),
)

#let term(s) = text(font: ("Cascadia Mono", "Consolas"), size: 9pt, s)

#let shot(path, caption, width: 100%) = figure(
  image(path, width: width),
  caption: caption,
)

#let diagram(path, caption, width: 100%) = figure(
  image(path, width: width),
  caption: caption,
)

#let table2(header, rows) = table(
  columns: (1fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  align: (left, left),
  table.header(header.at(0), header.at(1)),
  ..rows.flatten(),
)

#let table3(header, rows) = table(
  columns: (1fr, 1.5fr, 2.2fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  align: (left, left, left),
  table.header(header.at(0), header.at(1), header.at(2)),
  ..rows.flatten(),
)

#include "00-front.typ"
#include "01-concepts.typ"
#include "02-install.typ"
#include "03-interface.typ"
#include "04-workspaces.typ"
#include "05-editor.typ"
#include "06-search.typ"
#include "07-terminal.typ"
#include "08-agents.typ"
#include "09-scm.typ"
#include "10-debug.typ"
#include "11-lsp.typ"
#include "12-work.typ"
#include "13-library-projects.typ"
#include "14-receipts.typ"
#include "15-inspect.typ"
#include "16-settings.typ"
#include "17-operations.typ"
#include "18-troubleshooting.typ"
#include "90-appendix.typ"
