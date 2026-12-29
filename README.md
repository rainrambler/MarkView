# LiteSee

**English** · [简体中文](README.zh-CN.md)

A native Markdown editor and viewer written in Rust: **source on the left, live preview on the
right**. No Node, no browser, no embedded webview — it builds into a single binary you can
double-click.

![LiteSee showing a Markdown document split into an editor and a live preview](assets/screenshots/app.png)

```bash
cargo run                        # litesee.exe — English / international edition
cargo run --bin litesee-zh       # litesee-zh.exe — Simplified Chinese edition
cargo run -- notes.md            # open a file (or just drag one into the window)
```

## Features

**Editing**
- Line-number gutter. Soft-wrapped continuation lines are not numbered, so numbers stay aligned
  no matter how long a line gets.
- Markdown syntax highlighting that follows the light/dark theme.
- An accent bar in the gutter marks the current line.
- Undo / redo (⌘Z / ⌘⇧Z).
- One-shot formatting: bold, italic, strikethrough, inline code, link, list, blockquote, headings.
- Insert a table with a chosen size and alignment; the block is separated from surrounding text
  and the first header cell is selected for typing.
- Insert a local image as a path relative to the document (falling back to an absolute `file://`
  URI when needed); a selection becomes the image's alt text.
- Insert a footnote (⌘⌥F): places `[^N]` at the cursor and appends a matching `[^N]:`
  definition at the end; selected text becomes the note body.
- Find bar (⌘F) with a live match count and ⌘G / ⌘⇧G to step through matches. ⌘H adds a replace
  row for replacing the current match or all matches at once; replacements are case-sensitive
  aware, handle multi-byte text, and wrap around to the next match.

**Preview**
- Full GFM: tables, strikethrough, task lists, footnotes, alerts.
- Footnote definitions are collected into an end-of-document notes area, matching the HTML export.
- Syntax-highlighted code blocks (syntect); inline and local images both render.
- **Mermaid diagrams are drawn for real** — parsed, laid out and rasterised in pure Rust, with no
  Node or browser involved. If the syntax is broken, the block falls back to showing its source.
- **LaTeX math** (`$...$` inline, `$$...$$` on its own line) is typeset by RaTeX — KaTeX's Rust
  port — with the KaTeX fonts compiled into the binary. Baselines line up with the surrounding
  text and it follows the light/dark theme. Broken formulas fall back to showing their source.
- **Task-list checkboxes in the preview are clickable**, and the change is written back to the
  source text.

**Files**
- Native file dialogs (rfd).
- CRLF / LF and the UTF-8 BOM are preserved exactly on save, so you never pollute a git diff.
- Export to HTML: a self-contained file with its own stylesheet that follows the system
  light/dark setting and prints cleanly. Formulas are baked in as inline SVG — vector, themed
  via `currentColor`, no KaTeX script and no network; the cost is a somewhat larger file.
  GFM footnotes are numbered by first reference and collected into a styled end-of-document
  section with back-links.
- Export to Word (`.docx`): a real editable document, not an HTML file with a new extension.
  Headings, lists, tables, task lists, footnotes / endnotes and links become native Word
  objects; local images, Mermaid diagrams and formulas are embedded as PNGs, so the file is
  self-contained. The View → Math switch applies here too, and View → Word endnotes chooses
  whether GFM footnotes export as page footnotes (default) or endnotes.
- Recent-files list, drag and drop, and `litesee notes.md` on the command line.
- Unsaved changes are caught before the window closes or another file is opened.
- **External change detection**: if an open file is edited or deleted elsewhere, you're asked to
  reload from disk, overwrite it with your version, or keep editing. Unresolved conflicts are
  confirmed again before saving, so external edits are never silently overwritten.

**Interface**
- Outline sidebar; clicking a heading jumps to that line (and `#` inside fenced code blocks is
  correctly ignored).
- Three layouts: editor only / split / preview only (⌘1 / ⌘2 / ⌘3).
- Light and dark themes (follow the system, or force either), ⌘+ / ⌘- to zoom.
- Window size, panel widths, preferences and recent files are all remembered.
- **Two independent executables** built from one shared codebase:
  - `litesee.exe` — English / international edition: core editor, preview and HTML / Word
    export. It is structured so more Western languages can be added later.
  - `litesee-zh.exe` — Simplified Chinese edition: adds China-focused article-publishing tools
    (source adaptation, article HTML export and WeChat / Zhihu reading themes).
  - The two executables keep separate preferences and do not switch into each other's language.
## Keyboard shortcuts

On macOS these use ⌘; elsewhere `Command` maps to Ctrl.

| Key | Action |
| --- | --- |
| ⌘N / ⌘O | New / Open |
| ⌘S / ⌘⇧S | Save / Save As |
| ⌘E / ⌘⇧E | Export as HTML / Word document |
| ⌘1 / ⌘2 / ⌘3 | Editor only / Split / Preview only |
| ⌘⇧O / ⌘⇧L | Outline / Line numbers |
| ⌘⇧T | Cycle theme |
| ⌘+ / ⌘- / ⌘0 | Zoom in / out / reset |
| ⌘Z / ⌘⇧Z | Undo / Redo |
| ⌘B / ⌘I / ⌘⇧X | Bold / Italic / Strikethrough |
| ⌘K / ⌘⇧C | Link / Inline code |
| ⌘⇧U / ⌘⇧P | Bullet list / Blockquote |
| ⌘⌥1 / ⌘⌥2 / ⌘⌥3 | Heading 1 / 2 / 3 |
| ⌘⌥T / ⌘⌥I / ⌘⌥F | Insert table / image / footnote |
| ⌘F | Open the find bar |
| ⌘H | Open the find / replace bar |
| ⌘G / ⌘⇧G | Next / previous match |

## Building

Rust **1.95 or newer** (the crate uses edition 2024).

```bash
git clone <this repo>
cd litesee
cargo build --release
./target/release/litesee          # English / international edition
./target/release/litesee-zh       # Simplified Chinese edition
```

Or install it into your `PATH`:

```bash
cargo install --path .
```

### macOS app bundle

macOS ignores window-level icons — the Dock and Finder only read `CFBundleIconFile` from an
`.app` bundle. To get the real icon, build the bundle:

```bash
packaging/build-app.sh                 # -> dist/LiteSee.app (English / international)
EDITION=zh packaging/build-app.sh      # -> dist/LiteSee 中文版.app (Simplified Chinese)
```

### Windows executable icon

Explorer takes the icon from the **executable's own resources**, so it has to be linked in at
build time — `ViewportBuilder::with_icon` in `main.rs` only affects the title bar and taskbar, and
nothing can change the file's icon at runtime. `build.rs` handles this by compiling
`assets/litesee.rc`, which references `assets/AppIcon.ico`:

```powershell
cargo build --release           # target/release/litesee.exe already carries the icon
```

The `.ico` is generated from code like every other icon — it is never drawn by hand or exported
from a design tool:

```bash
cargo run --release --example make_icon    # rewrites assets/AppIcon.ico (+ .icns on macOS)
```

### Windows release package

```powershell
pwsh -File packaging/build-release.ps1
# -> dist/litesee-<version>-<target>.zip      English / international (litesee.exe)
# -> dist/litesee-zh-<version>-<target>.zip   Simplified Chinese (litesee-zh.exe)
```

It builds with `--locked`, refuses to package an executable that has no icon resource, and
writes each zip next to a `SHA256SUMS.txt` in `sha256sum -c` format. macOS artifacts come from
`packaging/build-app.sh` instead.

### Microsoft Store (MSIX)

```powershell
pwsh -File packaging/msix/build-msix.ps1 -PackageVersion 1.0.0.0
# -> dist/msix/LiteSee_<version>_<arch>.msixupload (recommended) and .msix
```

The manifest identity is preset to `VeriToken.LiteSee` / `CN=6A789E0F-E2A4-4AA3-BF18-D79400E7AEA4`
/ `VeriToken` (override with `-IdentityName`, `-Publisher`, `-PublisherDisplayName` for another
account). The script fills the manifest from `packaging/msix/Package.appxmanifest.in`, generates
`resources.pri` for the scale/targetsize icon set, packs with MakeAppx and reads the package back
to verify it. Store submissions are re-signed by Microsoft, so no code-signing certificate is
needed. See `packaging/msix/README.md` for version rules, local sideload testing and submission
steps; Store copy, icons and the privacy policy live in `packaging/store/`.
`cargo run --release --example make_icon` also regenerates the MSIX assets and the 300×300 Store
tile.

## Project layout

```
build.rs           Build script: links the Windows icon resource (see above)
examples/
  make_icon.rs     Draws every icon size from code: .ico, .icns, MSIX/Store assets
assets/            Generated icons: AppIcon.ico (Windows), AppIcon.icns (macOS), PNG master
packaging/         macOS bundle, Windows zips, MSIX build (packaging/msix) and Store listing (packaging/store)
site/              English official website (static HTML/CSS/JS; assets in site/assets, sources in site/tools)
.github/           GitHub Actions workflow that deploys site/ to GitHub Pages
src/
  lib.rs           Shared library: window options, drag-and-drop, render backend, run(edition)
  edition.rs       Edition definitions: allowed languages, feature set, separate preferences
  main.rs          Entry point for litesee.exe (English / international edition)
  bin/
    litesee_zh.rs  Entry point for litesee-zh.exe (Simplified Chinese edition)
  app.rs           Application state machine: action queue, main loop, shortcut table
  beautify.rs      Simplified Chinese edition: article rules engine (Markdown -> styled HTML + notices)
  document.rs      Document model: disk I/O, CRLF/BOM fidelity, dirty flag
  prefs.rs         Preferences (serde-persisted through eframe storage)
  i18n.rs          UI string table (English / Simplified Chinese)
  markdown.rs      Pure logic: outline extraction, word count, HTML export
   docx.rs          Pure logic: Markdown events -> OOXML parts -> .docx zip
  mermaid.rs       Pure logic: split on mermaid fences, render, bitmap cache
  math.rs          Pure logic: LaTeX -> SVG (RaTeX) -> texture, formula cache
  fonts.rs         CJK font loading
  ui/
    mod.rs         Theme and style tweaks
    menu.rs        Top menu bar
    editor.rs      Editor: gutter, highlighting, find / replace bar, formatting actions
    preview.rs     Preview pane
    outline.rs     Outline sidebar
    status.rs      Bottom status bar
    dialogs.rs     About / shortcuts / unsaved-changes dialogs
    find.rs        Find / replace state and matching
tests/fixtures/    Manual fixtures (see Testing)
```

### Four design notes

**Interaction is a two-step process.** UI code only pushes *what the user wants* into a
`Vec<Action>`; everything is executed after all panels have been drawn. That way menu items and
keyboard shortcuts share one implementation, and drawing the UI never fights the borrow checker.
Actions such as `SaveAndProceed` append further actions to the end of the queue, so the dispatch
loop is allowed to grow while it runs.

**Line numbers are aligned from the galley, not from guesswork.** `TextEdit::show()` returns the
laid-out `Galley` together with its on-screen position (`galley_pos`), and every row in
`Galley.rows` carries a relative `pos` plus an `ends_with_newline` flag. So "which y does logical
line N start at" can be computed exactly — even when a long line is soft-wrapped into several
screen rows, the number is drawn only at the start of the logical line and **never drifts**. A
unit test pins this down (`soft_wrapped_continuation_does_not_start_a_new_line`).

**Mermaid has to be split out by hand.** `egui_commonmark` offers no hook for custom code-block
rendering (only inline HTML and math callbacks), so every fenced block goes through syntax
highlighting. When the preview sees a `mermaid` fence it splits the document at the fences: Markdown
segments still go to `egui_commonmark`, and Mermaid segments are rendered to a bitmap by
`merman` — again pure Rust, no Node, browser or subprocess. Splitting has a cost: syntax that
straddles a fence (a footnote reference separated from its definition, say) no longer resolves
across segments, which is why the split only happens when a Mermaid fence is actually present.

Bitmaps are cached by (source, light/dark, zoom factor, canvas colour) and only the segment that
changed is recomputed. Recomputing is not cheap — roughly half a second for a small diagram in a
debug build, dominated by parsing, layout and resvg rasterisation — so there is an extra 250 ms of
settling time after the last keystroke: while you type, the previous bitmap stays on screen, and
only once you stop does it get replaced. Colours come from `merman`'s host theme, fed with egui's
page background and light/dark flag: the default pipeline copies Mermaid and writes
`background-color:white` onto the root node, which is a glaring white slab on a dark UI (a unit
test pins that down as well).

**Math goes through the one hook `egui_commonmark` does offer.** `render_math_fn` hands over the
TeX source of each `$...$` / `$$...$$` span; `math.rs` parses and typesets it with RaTeX (KaTeX's
Rust port), exports the result as SVG with glyphs already flattened to paths, and lets `resvg`
rasterise it — `resvg` is already in the dependency tree via `merman`. The layout box reports
height and depth in em, so inline formulas sit on the same baseline as the text around them
(formulas taller than a line share their overflow half above, half below instead of colliding with
the neighbouring line). Textures are cached by (source, inline/display, colour, pixels-per-em) and
the darkest/lightest colour is baked into the raster rather than inverted afterwards, so the theme
and zoom factor both come out right in a single pass. A single formula costs well under a
millisecond in a release build, so there is no debounce here — only the edited formula is redrawn.

The HTML export reuses the same typesetting step: each formula is emitted as an inline `<svg>` whose
glyph outlines are already paths, sized in `em` so it tracks the font size and stays sharp when
printed, with `vertical-align: -<depth>em` for inline spans (the same trick KaTeX's HTML output
uses). The base paint colour becomes `currentColor`, so one file covers light and dark; a formula
that explicitly asks for `\color{red}` keeps its own colour. The export honours the same
*View → Math* switch as the preview.

The Word export takes a different road: rather than converting HTML to Word, it consumes the same
pulldown-cmark event stream and writes WordprocessingML parts (`document.xml`, `styles.xml`,
`numbering.xml`, `footnotes.xml`, relationships) straight into a zip. That keeps tables, footnotes
and hyperlinks editable in Word. Images are resolved relative to the document, and Mermaid blocks
and LaTeX formulas reuse the preview's pure-Rust renderers — baked to PNG at 2× so the finished
file is portable. The *View → Math* switch applies here as well; with it off, `$...$` stays literal.

## Testing

```bash
cargo test
```

- `ui/editor.rs` — lays out text for real inside a headless `egui::Context` and checks that
  soft-wrapped continuations are not numbered, that gutter y offsets strictly increase, that a
  trailing newline yields an extra line, and that Chinese text is measured in characters rather
  than bytes.
- `ui/find.rs` — matching, case insensitivity, wrap-around stepping, empty queries, replacing one
  or all matches (including multi-byte text, wrap-around and empty replacements).
- `math.rs` — renders formulas for real in a headless `egui::Context`: inline math stays on the
  text line and in reading order, display math gets its own centred line, broken LaTeX falls back
  to its source, textures are reused on the next frame, and a dark theme produces light glyphs.
- `markdown.rs` — HTML export turns math into inline SVG (with a baseline offset where the formula
  has depth), keeps explicit `\color{...}` colours, leaves broken formulas as source text, and
  leaves `$...$` alone when math is switched off.
- `docx.rs` — builds a real `.docx` in memory and reads it back: required parts, native
  headings/lists/tables/footnotes/hyperlinks, XML escaping, local image embedding, Mermaid and
  formula rasterisation, and the math switch (off → source text stays in the document).
- `mermaid.rs` — fence splitting: a `mermaid` fence nested inside another fence does not count,
  unterminated fences, CRLF, and the invariant that re-joining every segment reproduces the
  source byte for byte.
- `i18n.rs` — placeholder filling, English singular/plural selection, and a check that both
  language tables stay in lockstep.
- `edition.rs` — the two editions expose separate languages and preference files, and only the
  Simplified Chinese edition enables article beautification (the English preview ignores the
  WeChat / Zhihu reading themes).

`tests/fixtures/linetest.md` is a manual fixture: each line carries its own number inside the
text, so you can open it (`cargo run -- tests/fixtures/linetest.md`) and confirm that the gutter
agrees with what the document says.

## Dependencies

| Crate | Purpose |
| --- | --- |
| `eframe` / `egui` | Native window and immediate-mode UI (wgpu / Metal) |
| `egui_commonmark` + `pulldown-cmark` | Markdown / GFM rendering |
| `merman` | Mermaid rendering (pure Rust: parse + layout + SVG + rasterise) |
| `ratex-parser` / `ratex-layout` / `ratex-svg` | LaTeX math: parse, layout, SVG export (KaTeX's Rust port) |
| `resvg` | Rasterising the math SVG (already pulled in by `merman`) |
| `zip` | Packing the OOXML parts into a `.docx` (deflate only) |
| `base64` | Decoding `data:` image URIs during Word export |
| `arboard` | Simplified Chinese edition: writing the `text/html` clipboard flavour for article export |
| `syntect` (html) | Simplified Chinese edition: inline-coloured code blocks in article export |
| `egui_extras` | syntect syntax highlighting, image loading |
| `rfd` | Native file dialogs |
| `skrifa` | Validating that system fonts parse and reading their metrics (epaint panics if they do not parse) |

## About CJK fonts

egui ships Latin glyphs only, so CJK text renders as empty boxes unless a system font is added as
a fallback. At startup LiteSee walks a list of common paths (macOS → Linux → Windows) and takes
the first one that `skrifa` can parse. If none is found the app still runs — CJK text just shows
as boxes — and never crashes.

Testing on macOS 26 hit `/System/Library/Fonts/Hiragino Sans GB.ttc`; note that this machine has
**no** `PingFang.ttc`, which is why the candidate list cannot contain PingFang alone.

CJK fonts usually have very different ascent and line height from egui's bundled Latin font
(Hiragino Sans GB is 1.5 em tall, Ubuntu Light only 1.15 em). epaint derives a fallback glyph's
baseline as "its own ascent + half the line-height difference", which leaves Chinese sitting a few
pixels above English and digits on the same line. `fonts.rs` reads both fonts' metrics and uses
`FontTweak::y_offset_factor` to shift the CJK glyphs back onto the shared baseline; the value is
recomputed for whatever font the machine actually has.

## Screenshots in development

You can verify rendering on a machine without screen-recording permission — egui captures
through the app's own framebuffer rather than the OS:

```bash
LITESEE_SCREENSHOT=/tmp/shot.png cargo run -- demo.md
```

The app renders a few stable frames, writes the window contents to a PNG, and exits. Images
decode asynchronously, so if the document embeds a large image, give it more frames with
`LITESEE_SCREENSHOT_FRAMES=120`.

## Render backend on Windows

eframe's default wgpu backend also offers **Vulkan** on Windows, and wgpu enumerates adapters in
bit order with Vulkan first, so it readily picks the Intel iGPU's Vulkan driver. On some driver
versions `igvk64.dll` dereferences a null pointer while creating the surface / swapchain and the
process dies with `0xc0000005 STATUS_ACCESS_VIOLATION` — inside a C-level graphics driver, so
Rust's panic hook never runs and all you get is a meaningless exit code.

So `pick_render_backend()` in `main.rs` pins the backend to **DX12** on Windows and stays out of
that lottery. You can still override it by hand:

```powershell
$env:WGPU_BACKEND="gl"; .\litesee.exe      # or dx12 / vulkan
```

When diagnosing this kind of crash, Windows Event Viewer → "Application Error" names the faulty
module directly (in this case `igvk64.dll`).

## License

[MIT](LICENSE).
