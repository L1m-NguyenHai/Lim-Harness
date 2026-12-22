# Visual style — 22/12/2026

Reference: a desktop voice-studio screenshot supplied by the user. Taken from it: light grey sidebar, grey selected item, bordered status boxes in the top bar, thin card borders, one indigo accent, sans text. No assets copied.

- `tokens.css` holds the light and dark palettes; `check-colors.mjs` checks their contrast. `console.css` adapts the components.
- Top bar: run status, model picker, session title, context meter, browser, model parameters. The composer keeps only attachment, mode, web search and send.
- Memory, Cookbook, Plugin and Settings fill the workspace as pages, one at a time. Each can be detached as a window and put back; plugin panels are always windows.
- Mono type is for code and raw output only. Controls have 6px corners, cards 8px.
- The line under the composer says whether the message leaves this machine.

## Earlier style — 14/10/2026 (replaced)

Reference supplied by the user: https://www.figma.com/design/pe8nAegJz8dOxmt9ybKwlr/Untitled?node-id=1-2

The Stitch/Figma design is a style reference, not a request for exact screen reproduction. Adapted near-black surfaces (#030406/#080b0f), cyan accent (#38bdf8), fine dividers (#21262d), monospace type, dense session explorer, left-aligned message stream, docked composer, and a compact right inference inspector. Existing Lim vector logo and Lucide icons are retained. No mock telemetry, sandbox capability or hosted model values from the prototype are introduced.

Implementation: tokens.css defines the shared light/dark palette; console.css adapts existing component styling. Existing preferences migrate to dark once (`lim-console-style-v1`); light/dark switching continues to persist. Topbar model, temperature and context chips use actual selected settings. Chat, floating tools, memory and inference handlers remain in place.

Font stack uses local Cascadia Code / JetBrains Mono / Consolas; no remote fonts or new dependencies. After the council recommendations, normal messages and system prompt use 14px, important hints use 12px. Narrow viewports retain the existing sidebar rail and inference overlay.
