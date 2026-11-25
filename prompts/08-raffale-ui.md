# 08 — RAFFALE visual identity and pages

## /speckit-specify

Give the launcher RAFFALE's visual identity and a lively home page.

Requirements:
- Theme in RAFFALE's colors and typography (brand guidelines provided by the team in `ui/src/assets/brand/`), dark mode by default.
- Home: banner, "Play" button on the last used modpack, short news published by the team (title, image, date, link), links to social networks.
- News comes from an online file published like the catalog (same signature), so it can be edited without a new release. News content is player-facing and therefore in French.
- Resizable window with a minimum size; interface readable at 100 % and 150 % scaling.
- Full keyboard navigation, contrast compliant with WCAG 2.2 AA (SC 1.4.3, 1.4.11).
- Restrained animations, disabled when the system requests reduced motion.

Acceptance criteria:
- Identical rendering (within tolerance) on WebView2, WebKitGTK and WKWebView, verified by screenshots in CI.
- No remote content is loaded in the webview except news images from an allowed domain.

## /speckit-plan

- Design tokens (colors, spacing, radii, typography) as CSS variables, single source file.
- Fonts bundled locally (license verified), no Google Fonts at runtime.
- Strict Tauri CSP: `img-src` limited to the local asset protocol and allowed image domains; no `unsafe-eval`.
- News images: downloaded by the core and served locally (cache) rather than loaded directly by the webview, to keep the CSP strict.
- Visual regression screenshots: Playwright against the Vite-served frontend for each available engine (Chromium, WebKit); document the limitation (no automated native WebView2/WebKitGTK test inside the Tauri window).
- `prefers-reduced-motion` honored (Media Queries Level 5).
