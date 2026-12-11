# SEBO (Self-hosted Bookmarks)

Repo: https://github.com/mr-glubschi/sebo · Image: `ghcr.io/mr-glubschi/sebo`

Architecture, security model, development, performance and releasing are described in `README.md`. Read the relevant section before changing something there.

## Public repo

- The repo is public on purpose. Never add internal hosts, IPs, hostnames, ports of the own server or personal data; use `example.com` and neutral example IPs. Server details belong in `CLAUDE.local.md`.

## Language

- Everything in the repo and on the console is English: code, comments, tests, logs, CLI output, API errors, GUI, docs, commit messages, release notes. The GUI has no translations.

## Scope

- Stay minimal: new features only after discussion. Nothing from “Out of scope” in the README.
- No admin interface and no roles; users are managed via the CLI only.
- Never store page content, never encrypt the data, import/export only Netscape HTML.
- Check every UI change on narrow screens and with touch.
- Few dependencies: ask before adding one, enable only needed crate features, write small things yourself.

## Security invariants (never weaken)

- No response may reveal whether a username exists: dummy password and code check for unknown users, the same error “Wrong username, password or code”, silent invitations.
- Access to foreign data answers `404`, never `403`. Access checks only centrally in `library.rs` (`resolve`, `can_access`, `ACCESSIBLE`).
- Never log secrets, codes or QR codes. Compare secrets in constant time (`subtle`). Store only hashes of session tokens and recovery codes.
- Keep `security::LoginGuard` as it is (per username + global, not IP-based, wrong-code attempts count 24 h).
- Code check and session creation in one transaction. Every account action goes through `account_api::confirm`.
- Fetch foreign URLs only via `net::Fetcher`, never directly with reqwest.
- rustls stays on the `ring` provider, don't switch to `aws-lc-rs` without discussion (#27, see README “Fetching titles and images”).
- Limit all foreign input; check foreign HTML with `meta::nesting_within` before parsing; run CPU-heavy work only via `worker::run_limited`.
- `/share` must not trigger anything automatically.
- Migrations are immutable after release; changes always as a new migration.
- Strict CSP: no inline script, no `{@html}`. Titles and URLs from foreign pages only as text; links only with the server-checked URL and `rel="noopener noreferrer"`. Never serve SVG.
- Cookies: `__Host-` with HTTPS, `SameSite=Lax` + `Origin` check (not `Strict`).
- No gzip on `/api/auth/*`.
- The container must keep working with `--read-only --cap-drop=ALL --cap-add=CHOWN,SETUID,SETGID --security-opt=no-new-privileges` (checked by `.github/scripts/smoke-test.sh`). Data folder 700, files 600.

## Pitfalls

- Bump the cache name in `web/public/sw.js` when changing the service worker.
- Colors only via the `--ctp-*` variables in `app.css`; no `prefers-color-scheme` queries, transparency only as `color-mix(..., transparent)`.
- Never edit `web/src/lib/bindings/` by hand; run `cargo test`. `ts-rs` stays a dev dependency (`cfg_attr(test, ...)`).
- Folder colors: never darken palette colors to reach contrast in Latte; keep selection and drop markers subtle there.
- If the card ratio changes in the frontend, adjust `CARD_RATIO` in `images.rs`.
- A pure favorite toggle or bulk move must not change `updated_at`.
- Check `library::MAX_FOLDER_LEVELS` when creating, moving, sorting or merging folders.
- Don't render long lists all at once again; keep incremental rendering in `BookmarkView`.
- Don't make the performance reference values in the README noticeably worse.
- Incompatible changes (data format, environment variables, volume) only with a new major version.
- The interface must keep a visible link to the source code (AGPL §13).
- TypeScript stays on version 6 until `svelte-check` supports 7, see #24. Don't merge Dependabot bumps to TypeScript 7.

## Workflow

- Before every commit run all checks listed under “Development” in the README.
- A PR that changes the shipped app bumps the version in `Cargo.toml`, `Cargo.lock`, `web/package.json` and `web/package-lock.json` and names it in the title, e.g. `Folder colors (v2.2.0)`.
