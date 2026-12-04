#import "lib.typ": *

#page(margin: 0pt, header: none, footer: none, numbering: none)[
  #rect(width: 100%, height: 100%, fill: rgb("#0c1424"))[
    #place(top + left, dx: 2.2cm, dy: 2.0cm)[
      #text(size: 10pt, fill: rgb("#8fb3e8"), weight: "bold")[CODEDON]
      #v(0.3cm)
      #text(size: 34pt, fill: white, weight: "bold")[Technical Manual]
      #v(0.25cm)
      #text(size: 14pt, fill: rgb("#c8d6ea"))[Coding workstation · terminal-first agents · evidence]
      #v(0.9cm)
      #image("../evidence/ux/after-shell.png", width: 15.5cm)
      #v(0.35cm)
      #text(size: 9pt, fill: rgb("#9fb0c8"))[The codedon shell after the 2026 UX refinement pass.]
    ]
    #place(bottom + left, dx: 2.2cm, dy: -2.0cm)[
      #text(size: 11pt, fill: white)[Version 0.1.0]
      #linebreak()
      #text(size: 10pt, fill: rgb("#9fb0c8"))[Windows and macOS · Rust engine · Tauri shell]
      #linebreak()
      #text(size: 10pt, fill: rgb("#9fb0c8"))[Manual edition: 4 December 2026]
    ]
  ]
]

#pagebreak()

#block(width: 100%, fill: rgb("#172033"), inset: (x: 14pt, y: 12pt), radius: 3pt)[#text(fill: white, size: 20pt, weight: "bold")[Contents]]

This manual is organised around the work you do, not around the repository's phase history. Read the
first four chapters in order; the rest are reference chapters you can jump into.

#outline(title: none, indent: auto, depth: 2)

#v(1em)
#note[
  *How the PDF is organised.* Every chapter is bookmarked in the PDF sidebar. Figures are numbered;
  code and UI labels use the same spelling as the application. `Mod` means `Ctrl` on Windows and
  `Cmd` on macOS.
]

#block(width: 100%, fill: rgb("#172033"), inset: (x: 14pt, y: 12pt), radius: 3pt)[#text(fill: white, size: 20pt, weight: "bold")[Figures]]

#outline(title: none, target: figure, depth: 1)

#heading(level: 1)[About this manual]

This is a technical manual for a person using codedon to do real work. It documents the shipped
behaviour of the application, the operations behind each surface, the data it writes, the security
boundaries it enforces, and the failure modes you will meet. It is not a feature scorecard and it does
not describe a roadmap as if it were already built.

The screenshots are from the production web bundle running against the test command layer, or from
the committed evidence captures under `docs/evidence/`. Where a behaviour is only available with a
particular adapter, server, permission or operating system, the chapter says so.

#heading(level: 2)[Conventions]

#table(
  columns: (1.1fr, 3.4fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Convention], [Meaning]),
  [*Mod*], [Ctrl on Windows, Command on macOS],
  [*Activity*], [A destination in the left activity bar (Explorer, Search, Source control, …)],
  [*Dock*], [The resizable bottom panel (Terminal, Problems, Output, Debug, Tasks, Tools)],
  [*Workspace*], [A folder registered with the engine and explicitly trusted],
  [*Engine*], [The `codedond` local daemon that owns files, processes and storage],
  [*Shell*], [The Tauri desktop process that owns the window and OS integration],
  [*Typed refusal*], [An operation the app refuses with a machine-readable reason; it never pretends success],
  [*Figure*], [A screenshot or diagram; the caption names what to look for],
)

#heading(level: 2)[What you need before starting]

- Windows 10/11 with WebView2 (Windows 11 ships it), or macOS with the app bundle and Xcode
  command-line tools only if you build from source.
- A project folder you can read and write.
- Git, a language toolchain and any agent CLIs you want codedon to detect. The app works without
  them; the surfaces that need them explain what is missing.
- For Inspect on macOS: Accessibility and Screen Recording grants. For terminal/agent work: no
  special permission beyond the normal OS user boundary.

#warn[
  The current Windows installers are unsigned. SmartScreen may warn. The app does not phone home,
  does not upload crash records, and does not ship a telemetry client. Use the Diagnostics dialog to
  inspect the data directory and logs before granting trust to a folder.
]

