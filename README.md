# SEBO

**S**elf-hosted **Bo**okmarks

A lean, self-hosted bookmark manager for Unraid. Bookmarks appear as cards with a preview image, are organized in folders, can be marked as favorites and saved by drag and drop. Several users can share one container and create shared groups. Nothing more, nothing less.

## Features

- **Multiple users**: sign in with username, password and a code from an authenticator app (TOTP), plus recovery codes. Two-factor authentication is mandatory. Everyone only sees their own bookmarks and those of their groups.
- **Groups**: shared spaces with their own folders and links, see [Groups](#groups)
- **Self-service account**: change username and password, set up two-factor again (new app, new recovery codes), delete the account
- **Save bookmarks by drag and drop**: drag a link from another tab, the address bar or the bookmarks bar onto the page. Dropped on a folder in the sidebar, it goes straight there. Several links at once work too.
- **Add manually**: enter address, name and folder via “Add”. The page title is suggested, and a hint appears if the address is already saved.
- **Preview images**: the page's preview image (`og:image`, `twitter:image` and similar), otherwise the site's icon (touch icon, web app manifest, favicon, also from the home page), otherwise a colored initial
- **Three views**: cards, list and compact, sorted by name or date. The browser remembers view and sorting.
- **Favorites**: mark bookmarks as favorites. The favorites are the start page; “All bookmarks” is at `/all`. Every user has their own favorites, also for links in groups.
- **Grouped by folder**: a button next to the view selection shows all bookmarks in sections per folder, in the order of the sidebar: first your own folders and your own unsorted bookmarks, then each group. Inside a folder this includes all subfolders. Also works with search and favorites.
- **Folders and subfolders**: up to 32 levels deep, each with its own icon and color. You decide the order: drag a folder to the top or bottom edge of another folder, new folders go to the end. Drag bookmarks and folders onto a folder with the mouse, long-press and drag on a phone, or use “Move to …”. A subfolder moves to the top level when you drag it onto “Drop here: top level” above the folder tree.
- **Context menu**: right-click (or the ⋯ button, on phones) on a bookmark or folder offers the most important actions: open, edit, mark as favorite, move, copy link, delete.
- **Multi-selection**: click the circle that appears at the top left when hovering over a bookmark with the mouse, or choose “Select” in the context menu. Then click or tap more entries (Shift-click selects a range). Selected bookmarks can be moved, marked as favorites or deleted together, selected folders can be moved, deleted or merged together.
- **Live search**: fuzzy search by name and domain, hits appear while typing. Typos and accents are no problem (“arger” finds “Ärger”). The `/` key jumps to the search field, Enter opens the first hit.
- **Import and export**: in the HTML format that all browsers and Raindrop understand. Folders are kept, duplicate addresses are skipped. Imports always go into your own folders, the export contains each group as a separate folder. The format has no fields for favorites, folder icons and colors, so they are lost on export.
- **Phone-friendly**: installable as a web app; on Android save links directly via “Share”
- **Automatic backup**: a daily copy of the database, the last 7 days are kept
- **Light and dark**: colors from [Catppuccin](https://catppuccin.com/) (Latte light, Mocha dark). The button next to “Export” switches between system, light and dark; the default is system. The browser remembers the choice.

Only title, URL and preview images are stored, no page content. SEBO serves the images itself, so other sites don't learn when you look at your bookmarks.

### Who can see what?

Every user only sees their own folders and links and those of the groups they are a member of. SEBO does not encrypt the data, though: **whoever runs the server can read all links of all users** (in the database, the backups and the preview images). Other self-hosted bookmark managers such as linkding or Linkwarden work the same way. Only create an account on a SEBO whose operator you trust.

## Groups

A group is a shared space with its own folders and links. It appears in the sidebar as a separate section below “Folders”, with its own “Unsorted”.

- **Create**: “New group” in the sidebar. Whoever creates it is the first member.
- **Invite**: via the group's ⋯ menu, by username. The feedback is always the same, even if the name does not exist, so usernames cannot be probed. You can see whether someone accepted in the member list of the invite dialog.
- **Accept or decline an invitation**: open invitations are shown in the sidebar. Nobody notices a decline.
- **Equal rights**: there is no owner. Every member can create, edit, delete and sort folders and links, rename the group and invite more people. There is no trash. So only invite people you trust.
- **Moving**: links and folders can be dragged back and forth between your own folders and a group, or moved via “Move to …”. They are moved, not copied. Merging only works within the same space.
- **Leaving**: via the group's ⋯ menu. When the last member leaves, the group and all its folders and links are permanently deleted. The dialog points this out.
- **Freshness**: changes by other members appear the next time the page loads or when you return to the tab.

## Installation on Unraid

### 1. Create the container

**With the template (recommended):**

1. Download the template in the Unraid console:

   ```sh
   wget -O /boot/config/plugins/dockerMan/templates-user/my-sebo.xml https://raw.githubusercontent.com/mr-glubschi/sebo/main/unraid/sebo.xml
   ```

2. Open **Docker → Add Container** and select “sebo” under **Template**.
3. Adjust port and data path if needed. Set **Registration** to `true` if others should create their own accounts (see below).
4. Click **Apply**.

The template already sets the recommended security options (see below).

**By hand:** open **Docker → Add Container** and enter the following values:

| Field | Value |
|---|---|
| Name | `sebo` |
| Repository | `ghcr.io/mr-glubschi/sebo:latest` |
| Network Type | `bridge` |
| Port | container `8080` → host e.g. `8080` |
| Path | container `/data` → host `/mnt/user/appdata/sebo` |
| Variable `TZ` | `Europe/Berlin` |
| Extra Parameters | `--security-opt=no-new-privileges --cap-drop=ALL --cap-add=CHOWN --cap-add=SETUID --cap-add=SETGID --read-only --tmpfs=/tmp --memory=512m --pids-limit=256` |

The extra parameters harden the container: it cannot gain additional privileges, only has the three capabilities it needs to start (set the permissions on `/data` and switch to the user `PUID`/`PGID`), cannot write anything outside `/data` and can use at most 512 MB of memory (in everyday use SEBO only needs a fraction of that). SEBO itself never runs as root.

### 2. Create the first user

Run in the Unraid console (name: 3–32 characters of lowercase letters, digits and `. _ -`):

```sh
docker exec -it sebo add-user anna
```

1. Enter the password twice (at least 12 characters).
2. A QR code appears in the console. Scan it with an authenticator app (e.g. Aegis, 2FAS, Google Authenticator, 1Password). If the QR code is displayed distorted, the `otpauth://` address for manual entry is shown below it.
3. Open the web interface (`http://<unraid-ip>:8080`) and sign in with username, password and the code from the app.
4. Keep the **recovery codes** shown in a safe place. They let you in if you lose your phone.

The QR code is only shown in the console of the command, never in the container log.

### Self-registration (optional)

With `REGISTRATION=true` the sign-in page shows “Create account”. New users choose a name and password, scan the QR code directly in the browser and confirm it with a code. Only then does the account exist. Anyone who can reach the page can create an account this way and use storage and the fetching of titles and images. So only turn registration on while you need it, or only if SEBO is not publicly reachable.

## Managing users

There is no admin interface. Everything runs through the container's console, a restart is never needed:

| Command | Effect |
|---|---|
| `docker exec -it sebo add-user <name>` | create a user, the QR code for the authenticator app appears in the console |
| `docker exec sebo list-users` | list all users |
| `docker exec -it sebo reset-password <name>` | set a new password, signs out all of the user's devices |
| `docker exec -it sebo reset-2fa <name>` | reset two-factor (e.g. phone and recovery codes lost), new QR code in the console, all devices are signed out |
| `docker exec -it sebo delete-user <name>` | delete a user with all their own folders, links and images. Groups in which they are the last member are deleted too. |

Without `-it` the password can also be passed via standard input, e.g. `echo 'new-password' | docker exec -i sebo reset-password anna`. It then ends up in the console history, though.

Everything else every user does themselves under **Account** (the button with the username at the bottom of the sidebar): change username, change password (signs out other devices), set up two-factor again and delete the account. Each of these actions requires the password and a code. Two-factor authentication cannot be turned off.

### Fetching images again

| Command | Effect |
|---|---|
| `docker exec sebo refresh-images` | fetch preview images and icons again for all bookmarks that are missing one of them (e.g. after an update that knows more image sources) |
| `docker exec sebo refresh-images --all` | fetch them again for all bookmarks |

The running server works through the queue in the background, newly saved bookmarks still come first. Titles you changed yourself are kept, automatic titles are updated if the page changed its title. An image that cannot be found again is kept, a preview image you removed by hand comes back. Bookmarks to internal addresses are only included with `--all` (useful after turning on `ALLOW_PRIVATE_URLS`).

## Environment variables

| Variable | Required | Default | Description |
|---|---|---|---|
| `REGISTRATION` | no | `false` | set to `true` so new users can create their own account on the sign-in page |
| `PUID` / `PGID` | no | `99` / `100` | user and group that own the data |
| `TZ` | no | `Europe/Berlin` | time zone |
| `TRUST_PROXY` | no | `false` | set to `true` if SEBO runs behind a reverse proxy |
| `ALLOWED_HOSTS` | no | – | comma-separated list of the addresses SEBO is reachable at, e.g. `sebo.example.com,192.168.1.5`. Others are rejected (protection against DNS rebinding). Recommended. |
| `ALLOW_PRIVATE_URLS` | no | `false` | set to `true` so SEBO also fetches titles and favicons from internal addresses (e.g. `192.168.x.x`) |
| `LOG_LEVEL` | no | `info` | log verbosity (`error`, `warn`, `info`, `debug`) |
| `PORT` | no | `8080` | port inside the container |

### Bookmarks to internal services

Bookmarks to services on your home network (Home Assistant, the Unraid interface etc.) can always be saved. By default, however, SEBO does not fetch titles and images from such addresses. This prevents anyone from reaching devices on your network through SEBO. If you want automatic favicons there too, set `ALLOW_PRIVATE_URLS=true`.

One gap cannot be closed in general: a foreign web page can redirect SEBO to your own public IP address. Some routers (e.g. FRITZ!Box) answer that from the home network with their interface. SEBO only reads titles and images, sends nothing and cannot sign in anywhere. If you want to rule this out, disable access to the router interface via the public address.

## Access from outside

The app should not be exposed directly to the internet. For access on the go, use a reverse proxy with HTTPS (e.g. Nginx Proxy Manager, SWAG) or a VPN (e.g. WireGuard, Tailscale). Installing it as a web app on a phone requires HTTPS.

- Behind a reverse proxy set `TRUST_PROXY=true`.
- Set `ALLOWED_HOSTS` to your domain (and the LAN address, if needed).
- SEBO needs its own (sub)domain, e.g. `sebo.example.com`. A subpath like `example.com/sebo` is not supported.

## Updates

- `latest` (the default in the template) always gets the newest version, including new major versions. Before updating to a new major version (e.g. 2.0), read the release notes, they describe the necessary adjustments.
- `:2` only gets updates without incompatible changes. For fixed versions use `:2.0.0` or `:2.0`.
- Before every change to the database structure SEBO automatically creates a backup. Switching to an older version is not supported. Restore the backup from before the update instead.

## Backup

All data is in the folder `/mnt/user/appdata/sebo`:

- `app.db`: users, groups, bookmarks, folders and settings
- `images/`: preview images and favicons
- `backups/`: daily backups of the database as `sebo-YYYYMMDD.db` (the last 7, date in UTC), plus backups before database updates

The database and the backups contain the 2FA secrets of all users. SEBO therefore makes the folder readable only for its own user (`PUID`). Don't share `appdata/sebo` via SMB and keep copies safe.

The files in `backups/` are always consistent and can safely be copied while SEBO is running. Preview images are not included, SEBO fetches them again when needed (“Reload title and images”). In addition, you can create an HTML export via the web interface at any time.

**Restoring a backup:** stop the container, replace `app.db` with the desired backup (rename it to `app.db`), delete the files `app.db-wal` and `app.db-shm` if present, start the container.

## On the phone

- **Android (Chrome):** open SEBO via HTTPS, choose “Add to Home screen” or “Install app” in the menu. SEBO then appears in the “Share” menu of other apps: share a link, choose SEBO, pick a folder, save.
- **iPhone (Safari):** “Share” → “Add to Home Screen”. iOS does not support sharing to web apps. Copy the link and paste it with the paste button in the “Add” dialog. The installed web app has its own cookies, so you sign in there once more.
- To move a bookmark or folder, long-press it and drag it onto a folder in the menu. Folders can be reordered this way too: drag them to the top or bottom edge of another folder.
- The ⋯ button on cards and folders opens the menu with all actions, including “Select” for multi-selection.

## Design principles

SEBO is deliberately small. New features are only added after discussion.

- **Minimal feature set.** A favorite is a single flag, not a step towards tags. Folders can be sorted by dragging, bookmarks cannot.
- **Multiple users, no admin interface.** Users are managed only through the CLI in the container. Every user manages their own account. There are no roles.
- **Groups without owners.** All members have equal rights. A group lives until the last member leaves, then everything in it is deleted.
- **No page content.** Only title, URL, preview image and favicon are stored. No text, no HTML, no archive.
- **No encryption of the data.** The operator can read all links. End-to-end encryption would prevent the server from fetching images.
- **Netscape HTML only** for import and export, no vendor-specific formats.
- **Phones are first-class.** Every UI change is checked on narrow screens and with touch.
- **Few dependencies.** Only the needed crate features are enabled. Small things (sessions, routing, drag and drop) are written by hand.

### Out of scope

Tags, full-text search, notes, sync extensions, manual sorting of bookmarks, offline mode, encryption of the data, admin interface, roles in groups, live sync between group members, iOS shortcuts with an API token, an arm64 image, subpath deployment, screenshots via headless browser, scheduled image refresh.

## Architecture

| Part | Technology |
|---|---|
| Backend | Rust, Axum, SQLite via `tokio-rusqlite` (one connection, WAL), `rusqlite_migration`, `reqwest` + `rustls` (`ring`, `webpki-roots`), `scraper`, `image`, `resvg`, `totp-rs`, `tracing` |
| Frontend | Svelte 5 + Vite + TypeScript as an SPA (no SvelteKit), uFuzzy, plain CSS, embedded into the binary with `rust-embed` |
| PWA | `web/public/manifest.webmanifest` and a hand-written service worker `web/public/sw.js` that only caches `/assets/*` (never API or images) |
| Container | Alpine, amd64 only. The entrypoint sets permissions for `PUID`/`PGID` and switches via `su-exec`. The CLI commands are symlinks to `docker/sebo-as-user`. |

Layout: Rust backend in the project root (`src/`), Svelte frontend in `web/`, Docker files in `docker/`, Unraid template in `unraid/`.

### Data model

- Folders and bookmarks belong to exactly one user or one group (`user_id` or `group_id`, enforced by a `CHECK`). In the backend this is `Space` and `Place { folder_id, group_id }`, in the frontend `Place` with the helpers in `library.ts`. When a folder changes space, its whole subtree moves along.
- Favorites are per user (table `favorites`), also for bookmarks in groups.
- Folders are at most 32 levels deep (`library::MAX_FOLDER_LEVELS`, same as the import limit). This bounds recursion when merging and keeps the export complete.
- Folder order: `folders.position` per level, ties broken by name. New, imported and moved folders go to the end.
- Folder icons are a fixed selection from Lucide, folder colors a fixed palette; the database stores only the name or key.
- API types are generated from Rust with `ts-rs` into `web/src/lib/bindings/`.

### Frontend

- **Drag and drop** is written by hand (`web/src/lib/drag.svelte.ts`) with pointer events; touch starts dragging after a long press. Drop targets are marked with `data-drop` (folder ID, `none` = unsorted, `root` = top level, `fav` = favorites, `g:<id>` = a group's unsorted or top level). Folder rows also carry `data-reorder`: the top and bottom 30 % mean “before”/“after”, the middle “into”; expanded folders only accept “before”. Native dragging within the page is prevented.
- **Context menu** (`menu.svelte.ts`, `ContextMenu.svelte`): right-click or the ⋯ button, a bottom sheet on phones. A long press stays a drag.
- **Multi-selection** (`selection.svelte.ts`) holds either bookmarks or folders. Bulk actions use `POST /api/bookmarks/bulk`, `/api/folders/bulk-delete` and `/api/folders/merge`, each in one transaction. Merging combines subfolders with the same name like the import does.
- **Folder tree:** your own top level is stored under `null`, a group's under `rootKey(group)`.
- **Grouped view** (`library::groupByFolder`, stored as `sebo.grouped`): sections in tree order, own folders and unsorted first, then each group. The grouped order is also the order for range selection and “All”.
- **Appearance** (`theme.svelte.ts`): system → light → dark, stored as `sebo.theme`, applied in `main.ts` before mounting so there is no flash; it also adjusts `theme-color`.
- **Folder colors** (`folderColors.ts`, `--folder-*` in `app.css`) are one Catppuccin color each; no color means the accent. In Mocha all reach 3:1 contrast against the sidebar; in Latte the light shades cannot, and the palette takes precedence over the contrast rule. Selection and drop markers therefore stay subtle in Latte. Placeholders without an image get a palette color per hostname (`Thumb.svelte`).

### Routes

`/` favorites (start page), `/all`, `/unsorted` (own), `/g/<id>` (a group's unsorted), `/f/<id>` (a folder).

### Fetching titles and images

Fetching runs in the background, driven by `meta_status` in the database, so it survives restarts. At most 4 fetches run in parallel, free slots are filled right away, and the queue is processed newest first so a large `refresh-images` does not hold up new bookmarks. Status `skipped` means an internal address that is saved but not fetched.

Each image kind is a list of candidates in fixed priority, tried until one can be fetched and processed:

- **Preview image:** `og:image` → `twitter:image` → `itemprop="image"` → `rel="image_src"`
- **Icon:** `apple-touch-icon` → web app manifest icon (only without a touch icon) → `rel="icon"` → `/apple-touch-icon.png` → `/favicon.ico` → icons of the home page

Attempts are capped per bookmark; whatever was found before the 30-second deadline is kept. Fallbacks are only tried if the server answered (an HTTP error, not an unreachable host). After 3 aborted attempts a bookmark is marked `failed`. Preview images are cropped to the card ratio 1.91:1 before scaling and stored as JPEG, icons as PNG, both always re-encoded. Images are written under a temporary name first and only taken over if the bookmark still exists unchanged. On startup, image files without a bookmark and leftover `*.new` files are deleted.

TLS uses rustls with the `ring` provider. rustls deprecates `ring::default_provider()` because ring has no post-quantum key exchange (X25519MLKEM768); SEBO keeps it anyway (#27). TLS only fetches public pages for titles and images, so the practical risk is low; switching to `aws-lc-rs` was deliberately not chosen. The one call site in `net.rs` carries `#[expect(deprecated)]`.

`title_auto` marks a title the fetch may replace; an empty title is set to the hostname right away.

### Import and export

Netscape HTML in both directions (`netscape.rs`). The import runs in one transaction, merges folders with the same name at the same place and skips duplicate URLs, so a second import does not duplicate anything. Non-UTF-8 files are read as Windows-1252. Imports go into your own space; the export contains each group as a top-level folder. Folder order is kept; favorites, icons and colors are lost on export.

### Persistence and backups

All data lives under `/data`: `app.db`, `images/` and `backups/`. A daily copy `sebo-YYYYMMDD.db` is kept for 7 days; before every migration SEBO writes `sebo-before-migration-v<N>-<time>.db`. Migrations are immutable once released. A database with a higher version than the binary knows is not touched. 2.0 was a fresh start: the migrations begin at `001_schema.sql`, there is no code for data from 1.x.

### Library API and caching

`GET /api/library` returns the whole library with an ETag. The frontend sends it when polling (`If-None-Match`) and gets `304` if nothing changed; the response itself stays `no-store`. Library API and static files are gzip-compressed, `/api/auth/*` is not (no compression of secrets next to reflected data). A pure favorite toggle or bulk move does not change `updated_at`, because image URLs carry `?v=updated_at` and would all reload. Long lists are rendered incrementally (150 per step) instead of with virtual scrolling.

## Security model

- **Sign-in** is username + password (argon2, at least 12 characters) + TOTP. Two-factor authentication is mandatory. Usernames are `[a-z0-9._-]`, 3–32 characters, and are lowercased everywhere they are entered.
- **No user enumeration.** Unknown users get a dummy password and code check and the same error message. Invitations answer the same way for unknown names, members, duplicates and full inboxes; declining is invisible. Other users' folders, bookmarks, groups and images answer `404`, never `403`.
- **Failed attempts** slow down per username (3 free, up to 5 minutes) and globally (20 free per 15 minutes, up to 60 seconds, not reset by success). Attempts with the correct password but a wrong code count for 24 hours, so TOTP codes cannot be tried slowly.
- **Sessions** are cookies (`__Host-` prefix with HTTPS, `SameSite=Lax` plus an `Origin` check on changing requests). They expire after 30 days without use. Changing the password or setting up TOTP again signs out the user's other sessions; `reset-password` and `reset-2fa` sign out all of them. Every account action requires password + code.
- **Recovery codes** are Crockford Base32, 12 characters; O/0 and I/L/1 are corrected on input. The database only stores hashes of session tokens and recovery codes.
- **Registration** (`REGISTRATION=true`) creates the account only after the first code is confirmed. Pending registrations live in memory only (15 minutes, at most 50 open, 20 starts per 10 minutes, 5 wrong codes).
- **QR codes** only appear in the console of the CLI command or in the browser during setup, never in the log.
- **SSRF protection.** Every fetch of a foreign URL goes through one function that checks the IP after DNS resolution, pins it and checks every redirect. Internal addresses are only fetched with `ALLOW_PRIVATE_URLS=true`.
- **Input limits.** HTML 1 MB (only the head is parsed), images 5 MB plus a pixel limit, SVG without external resources, imports 20 MB / 50,000 bookmarks / 10,000 folders. Foreign HTML is checked for deep nesting before parsing. CPU-heavy work runs in a limited pool; image processing at most 2 at a time, 10 seconds each.
- **`/share`** never triggers anything automatically, because foreign pages can navigate there.
- **Frontend.** Strict CSP, no inline script, no raw HTML. Titles and URLs from foreign pages are only rendered as text; links use the server-checked URL and `rel="noopener noreferrer"`. Images are served from SEBO itself, never as SVG.
- **Container.** Runs with `--read-only --cap-drop=ALL --cap-add=CHOWN,SETUID,SETGID --security-opt=no-new-privileges`; the data folder is 700 and files 600 (`umask 077`), because the database contains the 2FA secrets.

## Development

```sh
cargo run                    # backend on 127.0.0.1:8080, data in ./data (.cargo/config.toml)
cd web && npm run dev        # frontend with hot reload, proxies /api to the backend
```

Checks (all run in CI, run them before every commit):

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test                   # also regenerates the TypeScript bindings in web/src/lib/bindings/
cargo deny check
cd web && npm run check && npm test
```

- `cargo test` writes the API types to `web/src/lib/bindings/`; commit them. CI fails if they are outdated.
- `cargo test -- --ignored` runs the tests that need the real internet.
- `npm test` in `web/` tests the pure frontend logic (`library.ts`, `dropTarget.ts`, `qr.ts`) with Node directly, without a test framework. Logic that should be tested lives in `.ts` files without runes.
- `npm run e2e` in `web/` (after `npm run build`, needs Playwright installed globally) runs the browser tests: registration, groups, invitations, account, phone view.
- CI also builds the image and runs `.github/scripts/smoke-test.sh` against it with the hardening options of the Unraid template.

### Styling

Colors come exclusively from [Catppuccin](https://catppuccin.com/palette/): Latte for light, Mocha for dark, accent Mauve. `app.css` defines each palette value once as `--ctp-*: light-dark(Latte, Mocha)`; everything else refers to these variables. The appearance is forced via `data-theme` on `<html>` (sets `color-scheme`), so there are no `prefers-color-scheme` queries. Transparency is `color-mix(..., transparent)` of a palette color. The app icon (`web/public/icon.svg` and the PNGs next to it) comes from the author's icon set and is copied in as finished files; `icon-maskable-512.png` is the full-bleed variant with the motif scaled into the 80 % safe zone. `icon-512.png` is also the container icon in the Unraid template.

### Secret scanning

The repository has a `.gitleaks.toml`. Set up the local pre-commit hook once (it is not versioned, `gitleaks` via Homebrew):

```sh
cat > .git/hooks/pre-commit <<'HOOK'
#!/bin/sh
command -v gitleaks >/dev/null 2>&1 || { echo "gitleaks missing: brew install gitleaks" >&2; exit 1; }
exec gitleaks git --pre-commit --staged --redact --no-banner --config .gitleaks.toml
HOOK
chmod +x .git/hooks/pre-commit
```

## Performance

Reference values (release build, 10,000 bookmarks):

| Metric | Value |
|---|---|
| Memory (server) | 17–21 MB |
| Import | 0.1 s |
| `GET /api/library` | 36 ms, 133 KB gzip |
| Frontend JS memory at 5000 bookmarks | ~33 MB |

Tokio runs with 2–4 worker threads regardless of the number of cores.

## Releasing

- Versions follow SemVer. Incompatible changes (data format, environment variables, volume) need a new major version and are described in the release notes, because the Unraid template uses `latest` and updates automatically, including major versions.
- A pull request that changes the shipped app bumps the version in `Cargo.toml`, `Cargo.lock`, `web/package.json` and `web/package-lock.json` and names it in the title, e.g. `Folder colors (v2.2.0)`. CI, Dependabot and docs-only pull requests get no version of their own.
- After the merge, tag `vX.Y.Z` on `main` and push the tag, then create the GitHub release with release notes. **The tag is the deployment:** `release.yml` builds the image, runs the smoke test and publishes `ghcr.io/mr-glubschi/sebo` as `X.Y.Z`, `X.Y`, `X` and `latest`.
- Base images in the Dockerfile are pinned by digest; Dependabot keeps them and all other dependencies up to date.

## License

SEBO is licensed under the [GNU Affero General Public License v3.0](LICENSE). You may freely use, modify and share SEBO. Anyone who distributes a modified version or runs it as a web service for others must make the modified source code available under the same license.

The folder icons come from [Lucide](https://lucide.dev) (ISC license, see `web/public/licenses/lucide.txt`).
