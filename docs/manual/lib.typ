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

#let shot(path, caption, width: 78%) = figure(
  image(path, width: width),
  caption: caption,
)

#let diagram(path, caption, width: 88%) = figure(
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
