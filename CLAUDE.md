# SEBO (Self-hosted Bookmarks)

Repo: https://github.com/mr-glubschi/sebo · Image: `ghcr.io/mr-glubschi/sebo`

Self-hosted bookmark manager in the style of Raindrop, deliberately reduced to the minimum. Runs as a single Docker container on Unraid, with multiple users and shared groups (since 2.0).

## Language

- Everything in the repo and on the console is English: code, comments, test names, log and CLI output, API errors, GUI texts, README, Unraid template, commit messages, release notes.
- The GUI is English only (no translations).

## Principles

- **Stay minimal.** New features only after discussion. No tagging (favorite is a single flag, not a step towards it), no full-text search, no notes, no sync extensions, no manual sorting of bookmarks (folders can be sorted by dragging), no offline mode.
- **Multiple users, no admin interface.** Users are managed only through the CLI in the container (`add-user`, `delete-user`, `list-users`, `reset-2fa <name>`, `reset-password <name>`). `refresh-images [--all]` queues bookmarks of all users for a new fetch (default: only those missing an image or icon, without `skipped`); no scheduled refresh on purpose. The queue is fetched newest first (`library::pending_ids`), so a large refresh doesn't hold up new bookmarks. Every user manages their own account (name, password, new TOTP, delete). No roles, no admins in the web interface.
- **No encryption of the data.** The operator can read all links (like linkding, Linkwarden, Raindrop); the README says so. Don't add E2E encryption, it would prevent the server from fetching images.
- **Groups without owners.** All members have equal rights (create, change, delete, rename, invite). A group lives until the last member leaves; then everything is deleted. No roles, no trash.
- **Don't store page content.** Only title, URL, OG image and favicon are stored. No text, no HTML, no archiving.
- **Images:** OG image first, favicon as fallback and for the list/compact view. No screenshots via headless browser. Each kind is a list of candidates in fixed priority, tried until the first one can be fetched and processed (`worker::fetch_all`): preview image `og:image` → `twitter:image` → `itemprop="image"` → `rel="image_src"`; icon `apple-touch-icon` → manifest icon (only without touch icon) → `rel="icon"` → `/apple-touch-icon.png` → `/favicon.ico` → icons of the home page. Attempts are capped per bookmark; what was found before the 30 s deadline is kept. Fallbacks only if the server answered (an HTTP error, not an unreachable host). Stored as JPEG (OG) and PNG (favicon), always re-encoded.
- **Import/export only in the Netscape HTML format.** No vendor-specific formats.
- **Must work on phones.** Check every UI change on narrow screens and with touch as well.
- **Few dependencies.** Enable only the needed crate features. Write small things (sessions, routing, drag and drop) yourself rather than adding a library.

## Security

- Sign-in = username + password (argon2 in `users`, at least 12 characters) + TOTP. 2FA is mandatory and cannot be turned off.
- Usernames only `[a-z0-9._-]`, 3–32 characters, enforced by a `CHECK` in the DB (`users::validate_username`). Input is lowercased (sign-in, invite, CLI, frontend while typing) so there is no confusion.
- Unknown user: dummy password check (`password::dummy_verify`) and dummy code check, same error message “Wrong username, password or code”. No response may reveal whether a name exists (not even invitations, see below).
- Changing the password and setting up TOTP again in the account sign out the user's other sessions, `reset-password`/`reset-2fa` sign out all of them. Every account action requires password + code (`account_api::confirm`, same delays as sign-in).
- QR codes only appear in the console of the CLI command or in the browser during registration/setup (as a grid `QrMatrix`, drawn as SVG in the frontend), never in the log.
- Registration (`REGISTRATION=true`, off by default): the account is only created after the code is confirmed. Pending registrations only in memory (`pending.rs`: 15 min, at most 50 open, 20 starts per 10 min, 5 wrong codes).
- Access to other users' folders, bookmarks, groups and images answers like “does not exist” (404), never 403. Access checks are central in `library.rs` (`resolve`, `can_access`, `ACCESSIBLE`).
- Invitations are silent: same response for unknown names, members, duplicate invitations and full inboxes (`groups::MAX_PENDING_INVITES`). Declining is invisible to others.
- Never log secrets and codes in plain text.
- Comparisons in constant time (`subtle`). The DB only holds hashes of session tokens and recovery codes.
- Failed attempts (`security::LoginGuard`): increasing delay per username (3 free, at most 5 min) plus a global one (15-min window, 20 free, at most 60 s, not reset by success). Don't remove it, don't switch to IP-based. Failed attempts with the correct password and a wrong code additionally count for 24 h and are not reset by a successful sign-in (protection against slowly trying TOTP codes).
- Sign-in: with a wrong password a dummy code check runs (same response time). Code check and session creation in one transaction.
- With HTTPS only accept the `__Host-` cookie. Optional `ALLOWED_HOSTS` against DNS rebinding.
- Session cookie `SameSite=Lax` + `Origin` check on changing requests (not `Strict`, otherwise opening via link and the share target break).
- **SSRF:** every fetch of foreign URLs goes through the central fetch function with an IP check after DNS resolution, a pinned IP and individually checked redirects. Internal addresses only with `ALLOW_PRIVATE_URLS=true`. Bookmarks to internal addresses may still always be saved.
- Limit all foreign input (HTML 1 MB, image 5 MB + pixel limit, SVG without external resources, import 20 MB / 50,000 bookmarks / 10,000 folders).
- Check foreign HTML (pages, import files) with `meta::nesting_within` before parsing: html5ever needs quadratic time for deep nesting, recursive code would blow the stack. From pages only parse the head (up to `<body`).
- CPU-heavy work only via `worker::run_limited` (the slot stays taken until the thread is done).
- `/share` must not trigger anything automatically (no preview, no saving): foreign pages can navigate there.
- Data folder 700, files 600 (`umask 077` in the container): the database contains the 2FA secrets.
- Migrations are immutable after the first release, changes always as a new migration.
- Strict CSP, no inline script, no `{@html}` in the frontend. Serve images only from our own server, never SVG.
- Titles and URLs come from foreign pages: in the frontend only output them as text, never as HTML. Links only with the URL checked by the server and `rel="noopener noreferrer"`.
- Images are first written under a temporary name and only taken over if the result was saved (bookmark not deleted/changed meanwhile). Fetches have an overall deadline (30 s), image processing is limited (2 at a time, 10 s). After 3 aborted attempts: `failed`.

## Technology

- Backend: Rust, Axum, SQLite via `tokio-rusqlite` (one connection, WAL), `rusqlite_migration`, `reqwest` + `rustls`, `scraper`, `image`, `resvg`, `totp-rs`, `tracing`
- Frontend: Svelte 5 + Vite + TypeScript as an SPA (without SvelteKit), uFuzzy, plain CSS. PWA without a plugin: `web/public/manifest.webmanifest` and our own `web/public/sw.js`, which only caches `/assets/*` (never API or images). Bump the cache name when changing the service worker.
- Drag and drop written by hand (`web/src/lib/drag.svelte.ts`): pointer events, touch after a long press, drop targets via `data-drop` (folder ID, `none` = unsorted, `root` = top level, `fav` = favorites). Folder rows also have `data-reorder`: when dragging a folder, the top/bottom edge (30 %) means “before”/“after”, the middle “into”; expanded folders only “before”. Native dragging within the page is prevented.
- Context menu (`menu.svelte.ts`, `ContextMenu.svelte`): right-click or ⋯ button, on phones as a bottom sheet. A long press stays dragging. Multi-selection (`selection.svelte.ts`) either bookmarks or folders, started via “Select” in the menu or (mouse only) via the circle that appears at the top left when hovering over a bookmark (Ctrl-click stays “new tab”).
- Bulk actions via `POST /api/bookmarks/bulk`, `/api/folders/bulk-delete`, `/api/folders/merge`, each in one transaction. Merging combines subfolders with the same name like the import does.
- Folder icons: fixed selection from Lucide (`web/src/lib/folderIcons.ts`, `lucide` only as a dev dependency, imported individually). The DB only stores the name (`[a-z0-9-]`), rendered via `<svelte:element>` without `{@html}`. Unknown names show the default folder.
- Colors: exclusively Catppuccin, Latte for light, Mocha for dark (https://catppuccin.com/palette/, roles per the style guide). `app.css` holds the palette values once as `--ctp-*: light-dark(Latte, Mocha)`, everything else refers to them; no `prefers-color-scheme` queries, otherwise the forced appearance doesn't apply. Transparency only as `color-mix(..., transparent)` of a palette color. Accent = Mauve, shadow/dimming = Mocha Crust, background behind favicons = Latte Base. Placeholders without an image get an accent color of the palette per hostname (`Thumb.svelte`). The PNG icons are rendered from `web/public/icon.svg`.
- Appearance (`theme.svelte.ts`): the button next to import/export switches system → light → dark, stored as `sebo.theme`, default system. Forced via `data-theme` on `<html>` (sets `color-scheme`), applied in `main.ts` before mounting the app, also adjusts `theme-color`.
- Folder colors: fixed palette (`folderColors.ts`, values as `--folder-*` in `app.css`, one Catppuccin color each), the DB only stores the key, no color = accent color. In Mocha all have at least 3:1 contrast against the sidebar (also when selected and as drop marker); in Latte the light shades don't reach that on any Latte background. The palette takes precedence over the contrast rule (no darkened colors outside Latte). So keep selection and drop markers subtle in Latte.
- Folders at most 32 levels deep (`library::MAX_FOLDER_LEVELS` = import limit), checked when creating, moving, sorting and merging. Limits the recursion when merging and keeps the export complete.
- Folder order: `folders.position` per level, ties broken by name (existing folders all have 0). New, imported and folders moved via edit go to the end. Sorting via `POST /api/folders/order` with the whole level.
- Routes: `/` = favorites (start page), `/all`, `/unsorted` (own), `/g/<id>` (a group's unsorted), `/f/<id>`.
- Ownership: folders and bookmarks belong to exactly one user (`user_id`) or one group (`group_id`), enforced by a `CHECK` in the DB. In the backend `Space` and `Place { folder_id, group_id }` (`group_id` only without a folder), in the frontend `Place` from `api.ts` with the helpers in `library.ts` (`placeKey`, `samePlace`, `placeName` …). When a folder changes space, the whole subtree moves along; afterwards `prune_favorites`.
- Favorites per user (table `favorites`), no longer a column.
- Frontend tree: the top level of your own folders under `null`, that of a group under `rootKey(group)` (= `-group`). Drop target `data-drop="g:<id>"` = unsorted or top level of the group. Export: each group as a top-level folder, import only into your own space. Merging only within one space.
- Grouped view (toggle in the toolbar, off by default, stored as `sebo.grouped`): sections per folder in tree order, first your own folders and your own unsorted, then per group its folders and its unsorted (`library::groupByFolder`). Inside a folder it also shows all subfolders. The grouped order is `visible`, so range selection and “All” match. Incremental rendering counts across all sections.
- Long lists are rendered incrementally (`BookmarkView`, 150 per step). Don't render everything at once again, at 5000 bookmarks that costs many times the memory.
- API types are generated from Rust with `ts-rs` (`cargo test` writes them to `web/src/lib/bindings/`), don't maintain them by hand. CI checks that they are up to date. ts-rs is only a dev dependency (`cfg_attr(test, ...)`).
- The frontend is embedded into the binary with `rust-embed`
- Image fetching runs in the background via `meta_status` in the DB (max. 4 in parallel), survives restarts. Status `skipped` = internal address, not fetched.
- Fetch foreign URLs only via `net::Fetcher` (SSRF protection), never directly with reqwest. TLS: rustls with `ring` and `webpki-roots`.
- Tests with the real internet: `cargo test -- --ignored`
- Frontend logic (`library.ts`, `dropTarget.ts`, `qr.ts`): `npm test` in `web/` (Node runs TypeScript directly, no test dependency). So keep pure logic in `.ts` files without runes.
- End-to-end in the browser (registration, groups, invitations, account, phone view): `npm run e2e` in `web/` after `npm run build`, needs Playwright globally.
- All persistent data lives under `/data` (one volume): `app.db`, `images/`, `backups/` (daily `sebo-YYYYMMDD.db`, 7 copies, `backup.rs`; before a migration `sebo-before-migration-v<N>-<time>.db`)
- Import/export: `netscape.rs` (parser and export), `library::import` (one transaction, merge folders with the same name, skip duplicate URLs)
- gzip only for the library API and static files, not for `/api/auth/*` (don't compress secrets next to reflected data)
- Container: Alpine, the entrypoint sets permissions for `PUID`/`PGID` (default 99/100) and switches via `su-exec`. The CLI commands are symlinks to `docker/sebo-as-user` (also runs as PUID:PGID). Must run with `--read-only --cap-drop=ALL --cap-add=CHOWN,SETUID,SETGID --security-opt=no-new-privileges` (as in the Unraid template `unraid/sebo.xml`). CI checks this with `.github/scripts/smoke-test.sh`.
- Base images in the Dockerfile pinned by digest, Dependabot updates them.
- amd64 only, image tags follow semver via GitHub releases. The Unraid template uses `latest` and updates automatically, also to new major versions. Still, incompatible changes (data format, environment variables, volume) only with a new major version and described in the release notes.
- No subpath deployment

## Deliberate decisions

- Not implemented: encryption of the data, admin interface, roles in groups, live sync between group members, iOS shortcuts with API token, arm64 image, manual sorting of bookmarks, offline mode, subpath deployment. Long lists are rendered incrementally instead of virtual scrolling.
- 2.0 is a fresh start without legacy: no code and no checks for data from 1.x, the migrations start at `001_schema.sql` (immutable since the 2.0 release). Only the release notes describe the move. In general: a database with a higher version than known is not touched.
- On startup `library::remove_orphan_images` deletes image files without a bookmark and leftover `*.new` (before fetching starts).
- `add-user`, `reset-2fa` and `reset-password` show the QR code or read the password in the console of the command (twice, hidden, in a terminal, otherwise one line from stdin), never in the log. `delete-user` asks for confirmation with `yes`.
- Sessions expire after 30 days without use. Sign out everywhere: change password, set up TOTP again, `reset-password` or `reset-2fa`.
- Recovery codes: Crockford Base32, 12 characters, O/0 and I/L/1 are corrected on input.
- rustls with `ring` + `webpki-roots` (aws-lc-rs would need CMake/NASM in the build).
- Status `skipped` = internal address, saved but not fetched. `title_auto` = the title may be replaced by the fetch; an empty title sets the hostname right away.
- The import merges folders with the same name at the same place and skips duplicate URLs, so a second import doesn't duplicate anything. Non-UTF-8 files are read as Windows-1252.
- Favorites, folder icons and colors are lost on Netscape export (the format has no fields for them). The folder order is kept, also on import.
- A pure favorite toggle or bulk move doesn't change `updated_at`, otherwise all preview images reload (`?v=updated_at`).

## Performance

- Reference values (release build, 10,000 bookmarks): 17–21 MB RAM, import 0.1 s, `GET /api/library` 36 ms and 133 KB gzip, frontend ~33 MB JS memory at 5000 bookmarks. Don't make these noticeably worse.
- `GET /api/library` has an ETag; the frontend sends it when polling (`If-None-Match`) and gets 304 for unchanged data. The response stays `no-store`.
- Tokio with 2–4 worker threads, regardless of the server's core count.
- Preview images are cropped to the card ratio 1.91:1 before scaling (saves RAM while scaling and disk space). If the card ratio changes in the frontend, adjust `CARD_RATIO` in `images.rs`.
- The background fetch fills free slots right away (no waiting for whole batches).

## Documentation

- `README.md`: feature description and installation on Unraid, for the GitHub repo. Update it for new features or environment variables.
- License: AGPL-3.0-only. The interface must contain a visible link to the source code (GitHub repo) (AGPL §13).

## Development

- Layout: Rust backend in the project root (`src/`), Svelte frontend in `web/`, Docker files in `docker/`.
- Start the backend: `cargo run` (thanks to `.cargo/config.toml` data goes to `./data`).
- Frontend with hot reload: `cd web && npm run dev`, proxies `/api` to `127.0.0.1:8080`.
- Before every commit: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`, in `web/`: `npm run check` and `npm test`.
- TypeScript stays on version 6 until `svelte-check` supports TypeScript 7 without workarounds.
- Updates come via Dependabot.

## Releases

- Versions follow SemVer; what needs a new major version is described under "Technology" (image tags).
- A PR that changes the shipped app (features, fixes, behavior) bumps the version in `Cargo.toml`, `Cargo.lock`, `web/package.json` and `web/package-lock.json` in the same PR and names it in the title, e.g. `Folder colors (v2.2.0)`.
- CI-, Dependabot- and docs-only PRs get no version of their own; their changes ship with the next release.
- After the merge: tag `vX.Y.Z` on `main` and push it, then create the GitHub release with release notes (`gh release create`).
- The tag is the deployment: `release.yml` builds and publishes the image, and installations on `latest` update automatically.
