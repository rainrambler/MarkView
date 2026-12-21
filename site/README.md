# LiteSee website

The English marketing site for LiteSee: `index.html` (landing page) and `privacy.html`
(privacy policy). It is a plain static site with **no build step, no external fonts, no trackers
and no cookies** — every asset is local, matching the app's offline-by-design story.

```
site/
  index.html              Landing page
  privacy.html            Privacy policy (linked from the footer and store listings)
  styles.css              Dark theme, responsive layout, no dependencies
  main.js                 Mobile nav, copy button, interactive checklist demo, scroll reveal
  assets/                 Optimized icons, responsive screenshots, social card
  tools/build_assets.py   Regenerates icons + screenshots from the app's generated masters
  tools/og-card.html      Source for assets/og-image.png (rendered with a headless browser)
  .nojekyll, robots.txt
```

## Preview locally

```powershell
python -m http.server 8080 --directory site
# open http://localhost:8080/
```

Any static file server works; the pages also open directly from disk. All internal links and
asset paths are relative, so the site works at a custom domain or under a GitHub Pages project
path (`https://<user>.github.io/LiteSee/`).

## Deploy

The workflow in `.github/workflows/pages.yml` publishes `site/` with GitHub Pages on every push
to `main` that touches the site.

1. Push the repository to GitHub.
2. In **Settings → Pages**, set **Source** to **GitHub Actions**.
3. Run the workflow (or push a change under `site/`). The deployed URL appears in the workflow's
   `github-pages` environment.

Any other static host (Cloudflare Pages, Netlify, S3, nginx) works too: upload the contents of
`site/`.

Before announcing the site, replace the relative `og:image` meta values in `index.html` and
`privacy.html` with absolute URLs on the final domain, and add a canonical URL if desired.

## Regenerating assets

App icons and screenshots in `assets/` are generated from code in the main project; the website
assets are derived from those masters rather than edited by hand:

```powershell
python site/tools/build_assets.py
```

This produces the icons (`icon-512.png`, `icon-256.png`, `favicon-32.png`, `favicon.ico`,
`apple-touch-icon.png`) and responsive screenshot variants
(`screenshot-split-{960,1920}.{webp,png}`) from `assets/icon_1024.png`,
`assets/AppIcon.ico` and `assets/screenshots/app.png`.

The 1200×630 social card is `tools/og-card.html`; render it with a Chromium-based browser:

```powershell
$browser = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$out = (Resolve-Path site\assets).Path + '\og-image.png'
$url = 'file:///' + ((Resolve-Path site\tools\og-card.html).Path -replace '\\','/')
& $browser --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 `
  --window-size=1200,630 "--screenshot=$out" $url
```

## Editing notes

- **Links:** download buttons point at
  `https://github.com/rainrambler/litesee/releases/latest`, source links at
  `https://github.com/rainrambler/litesee`. When the Microsoft Store listing goes live, replace
  the "Microsoft Store · Coming soon" pill in the download panel with the store link, and update
  the FAQ answer about store availability.
- **Copy:** product claims should stay in sync with `README.md` (features, formats, system
  requirements). This site describes the English / international edition (`litesee.exe`) and
  intentionally omits the Chinese-edition-only article beautification tools (WeChat/Zhihu);
  keep those out of the English site and `listing.en-US.md`.
  Update `listing.en-US.md` in `packaging/store/` when store copy changes.
- **Editions:** both executables are built from the same codebase; `litesee.exe` is the English /
  international edition and `litesee-zh.exe` is the Simplified Chinese edition. Mention that the
  English edition is structured to add more Western languages later.
- **Screenshot:** the hero uses `assets/screenshot-split-1920.webp` / `.png`; replace the master
  in `assets/screenshots/app.png` (for example with a new capture from the app's screenshot hook)
  and rerun `build_assets.py`.
- **Accessibility:** keep the skip link, focus styles, `aria-expanded` on the mobile nav and
  labels on the demo checkbox controls intact. Motion is disabled under
  `prefers-reduced-motion`.
