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

## License

SEBO is licensed under the [GNU Affero General Public License v3.0](LICENSE). You may freely use, modify and share SEBO. Anyone who distributes a modified version or runs it as a web service for others must make the modified source code available under the same license.

The folder icons come from [Lucide](https://lucide.dev) (ISC license, see `web/public/licenses/lucide.txt`).
