# Microsoft Store listing — English (en-US)

Copy each section into the matching field in Partner Center. Replace anything in `<angle brackets>`.
The package declares English and Simplified Chinese resources; upload this listing for **en-US**
and `listing.zh-CN.md` for **zh-CN**.

## App name

LiteSee

(Must match the name you reserved in Partner Center. If your reserved name differs, pass
`-DisplayName` when building the MSIX.)

## Description

**LiteSee is a native Markdown editor and viewer for Windows — source on the left, live preview
on the right.** It is written in Rust and runs as a single desktop application: no Node.js, no
browser, no embedded WebView, and no online account.

Write GitHub Flavored Markdown with line numbers, theme-aware syntax highlighting and one-click
formatting commands. The preview renders tables, task lists, footnotes and alerts, highlights code
blocks, draws Mermaid diagrams natively, and typesets LaTeX math — all offline. Preview checkboxes
are clickable and write back to the source.

When the document is ready, export it as a self-contained HTML page, a real editable Word
document (.docx), or inline-styled article HTML for the WeChat and Zhihu editors. LiteSee
preserves CRLF/LF line endings and UTF-8 BOMs, detects files changed by other programs, and keeps
recent files and preferences on your device.

The interface is available in English and Simplified Chinese, with light/dark themes and three
reading layouts.

## Product features

- Split view: Markdown source and live preview side by side, plus editor-only and preview-only layouts
- Full GitHub Flavored Markdown: tables, task lists, strikethrough, footnotes and alerts
- Syntax-highlighted code blocks that follow the light or dark theme
- Mermaid diagrams parsed, laid out and rasterized natively — no Node.js or browser
- LaTeX math (inline and display) typeset with KaTeX-compatible layout
- Clickable task-list checkboxes in the preview that write changes back to the source
- Formatting commands and shortcuts for bold, italic, strikethrough, inline code, links, lists, blockquotes and headings
- Insert tables with a chosen size and alignment; insert local images as document-relative paths
- Find and replace with live match counts, case options and wrap-around navigation
- Outline sidebar; click a heading to jump to that line
- Source adaptation for WeChat and Zhihu, with a change preview before applying
- Export a self-contained HTML page with baked-in vector formulas
- Export a real editable Word document (.docx) with native headings, lists, tables, links and embedded images, diagrams and formulas
- Export inline-styled article HTML and copy it straight into the WeChat or Zhihu editor
- Preserves CRLF/LF and UTF-8 BOM; detects external edits and asks before overwriting
- Recent files, drag and drop, file arguments, and "Open with" support for .md and .markdown files
- English and Simplified Chinese interface; light, dark and system themes; Default, WeChat and Zhihu reading themes
- No telemetry, no online accounts and no browser, WebView or Node.js runtime required

## Search terms (up to 7)

markdown editor; markdown viewer; mermaid diagrams; latex math; export to word; html export; text editor

## Copyright and trademark info

© 2026 The LiteSee Authors. LiteSee is released under the MIT License.

## Support info

- Support: https://github.com/rainrambler/litesee/issues
- Website: https://github.com/rainrambler/litesee
- Privacy policy: host the text in `packaging/store/privacy-policy.md` on a public page and paste its URL here

(Replace with your own support site if you publish under a different one.)

## Privacy

LiteSee does not collect, transmit or share personal data. The package requests no network
capability. Documents stay where you opened them; preferences, window layout and the recent-file
list are stored locally on the device. See `privacy-policy.md` for the policy text.

## Screenshots (Desktop, en-US)

Upload `assets/screenshots/app.png` — 3840 × 2520 PNG, 1.3 MB (meets the ≥ 1366 × 768 requirement).

| File | Caption (≤ 200 chars) |
| --- | --- |
| `assets/screenshots/app.png` | Split view with the outline sidebar, syntax-highlighted Markdown source and live preview. |

One screenshot is required; Microsoft recommends at least four desktop screenshots (up to 10,
PNG, ≤ 50 MB each, 1366 × 768 or larger). See `packaging/store/README.md` for capture tips and how
to add more with the built-in screenshot hook.

## Store logo

Upload `packaging/store/AppTileIcon_300x300.png` — 300 × 300 PNG, 1:1 app tile icon.

Optional 16:9 Super hero art (1920 × 1080 or 3840 × 2160 PNG, no text, no UI) and 1920 × 1080
trailer thumbnails can be added later if you publish a trailer.

## Category

Developer tools (suggested primary category). Productivity is a reasonable alternative.

## System requirements

- Windows 10 version 1809 (build 17763) or later, or Windows 11
- x64 processor (an arm64 build can be produced with the same packaging script)
- DirectX 12–capable graphics adapter and driver (used by the app's wgpu renderer)
- No Node.js, browser, WebView2 or other runtime download is required

## Age rating

Complete the IARC questionnaire truthfully. The app has no objectionable content, no user-generated
content sharing, no online interaction, no ads and no in-app purchases; the expected result is a
general-audience / Everyone (3+) rating.

## Notes for certification

- **Restricted capability `runFullTrust`:** LiteSee is a native Win32 desktop application. Full
  trust is required to launch `litesee.exe`, display native open/save file dialogs, and read or
  write the Markdown files the user explicitly selects. It requests no other capabilities. It has
  no online accounts, no telemetry, no ads and no network capability.
- **No sign-in or test account required.**
- **Test steps:**
  1. Launch LiteSee from the Start menu. A blank document opens with the editor and preview.
  2. Use File → Open (or drag a `.md` file into the window) to open `README.md` or any Markdown
     document. Type in the editor and confirm the preview updates.
  3. Toggle View → Split / Editor / Preview, switch Edit → Language and View → Theme, and open
     View → Outline.
  4. Use File → Export as HTML and File → Export as Word document, saving to Documents.
  5. Right-click a `.md` file in File Explorer → Open with → LiteSee (on a clean install the user
     chooses the app once); confirm the file opens in LiteSee.
  6. Close the window with unsaved changes; confirm the unsaved-changes prompt appears.
- **Inputs:** mouse and keyboard only. No camera, microphone, location, contacts or notifications.
