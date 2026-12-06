# SEBO (Self-hosted Bookmarks)

Repo: https://github.com/mr-glubschi/sebo · Image: `ghcr.io/mr-glubschi/sebo`

Selbst gehostete Bookmark-Verwaltung im Stil von Raindrop, bewusst auf das Minimum reduziert. Läuft als einzelner Docker-Container auf Unraid, mit mehreren Benutzern und gemeinsamen Gruppen (seit 2.0). Sprache: Deutsch.

## Grundsätze

- **Minimal bleiben.** Neue Funktionen nur nach Rücksprache. Kein Tagging (Favorit ist ein einzelnes Merkmal, keine Vorstufe dazu), keine Volltextsuche, keine Notizen, keine Sync-Erweiterungen, keine manuelle Sortierung von Bookmarks (Ordner lassen sich per Ziehen sortieren), kein Offline-Modus.
- **Mehrere Benutzer, keine Admin-Oberfläche.** Benutzer verwalten nur über die CLI im Container (`add-user`, `delete-user`, `list-users`, `reset-2fa <name>`, `reset-password <name>`). Jeder Benutzer verwaltet sein Konto selbst (Name, Passwort, TOTP neu, löschen). Keine Rollen, keine Admins in der Weboberfläche.
- **Keine Verschlüsselung der Daten.** Der Betreiber kann alle Links lesen (wie linkding, Linkwarden, Raindrop); steht so in der README. Keine E2E-Verschlüsselung nachrüsten, sie würde den Bildabruf durch den Server verhindern.
- **Gruppen ohne Besitzer.** Alle Mitglieder gleichberechtigt (anlegen, ändern, löschen, umbenennen, einladen). Die Gruppe lebt, bis das letzte Mitglied austritt; dann wird alles gelöscht. Keine Rollen, kein Papierkorb.
- **Keine Seiteninhalte speichern.** Gespeichert werden nur Titel, URL, OG-Bild und Favicon. Kein Text, kein HTML, keine Archivierung.
- **Bilder:** OG-Bild zuerst, Favicon als Ausweichlösung und für Liste/Kompakt-Ansicht. Keine Screenshots per Headless-Browser. Gespeichert als JPEG (OG) und PNG (Favicon), immer neu kodiert.
- **Import/Export nur im Netscape-HTML-Format.** Keine anbieterspezifischen Formate.
- **Muss am Handy funktionieren.** Jede Oberflächenänderung auch auf schmalen Bildschirmen und per Touch prüfen.
- **Wenige Abhängigkeiten.** Bei Crates nur die nötigen Features aktivieren. Kleine Dinge (Sessions, Routing, Drag & Drop) lieber selbst schreiben als eine Bibliothek dazunehmen.

## Sicherheit

- Login = Benutzername + Passwort (argon2 in `users`, mindestens 12 Zeichen) + TOTP. 2FA ist Pflicht und lässt sich nicht abschalten.
- Benutzernamen nur `[a-z0-9._-]`, 3–32 Zeichen, per `CHECK` in der DB (`users::validate_username`). Eingaben werden klein gemacht (Login, Einladen, CLI, Frontend beim Tippen), damit es keine Verwechslungen gibt.
- Unbekannter Benutzer: Schein-Passwortprüfung (`password::dummy_verify`) und Schein-Codeprüfung, gleiche Fehlermeldung „Benutzername, Passwort oder Code falsch“. Keine Antwort darf verraten, ob es einen Namen gibt (auch nicht Einladungen, siehe unten).
- Passwortwechsel und TOTP-Neueinrichtung im Konto melden die anderen Sitzungen dieses Benutzers ab, `reset-password`/`reset-2fa` alle. Jede Kontoaktion verlangt Passwort + Code (`account_api::confirm`, gleiche Wartezeiten wie der Login).
- QR-Codes erscheinen nur in der Konsole des CLI-Befehls bzw. im Browser bei Registrierung/Neueinrichtung (als Raster `QrMatrix`, im Frontend als SVG gezeichnet), nie im Log.
- Registrierung (`REGISTRATION=true`, Standard aus): Konto entsteht erst nach bestätigtem Code. Offene Vorgänge nur im Speicher (`pending.rs`: 15 min, höchstens 50 offen, 20 Starts pro 10 min, 5 falsche Codes).
- Zugriff auf fremde Ordner, Bookmarks, Gruppen und Bilder antwortet wie „nicht vorhanden“ (404), nie 403. Zugriffsprüfung zentral in `library.rs` (`resolve`, `can_access`, `ACCESSIBLE`).
- Einladungen sind still: gleiche Antwort für unbekannte Namen, Mitglieder, doppelte Einladungen und volle Postfächer (`groups::MAX_PENDING_INVITES`). Ablehnen ist für andere unsichtbar.
- Geheimnisse und Codes niemals im Klartext loggen.
- Vergleiche in konstanter Zeit (`subtle`). In der DB nur Hashes von Session-Tokens und Wiederherstellungscodes.
- Fehlversuche (`security::LoginGuard`): ansteigende Wartezeit pro Benutzername (3 frei, höchstens 5 min) plus eine globale (15-min-Fenster, 20 frei, höchstens 60 s, durch Erfolg nicht zurückgesetzt). Nicht entfernen, nicht auf IP-basiert umstellen. Fehlversuche mit richtigem Passwort und falschem Code zählen zusätzlich 24 h lang und werden durch einen erfolgreichen Login nicht zurückgesetzt (Schutz gegen langsames Durchprobieren der TOTP-Codes).
- Login: Bei falschem Passwort läuft eine Scheinprüfung des Codes (gleiche Antwortzeit). Codeprüfung und Anlegen der Sitzung in einer Transaktion.
- Bei HTTPS nur das `__Host-`-Cookie akzeptieren. Optionale `ALLOWED_HOSTS` gegen DNS-Rebinding.
- Session-Cookie `SameSite=Lax` + `Origin`-Prüfung bei ändernden Anfragen (nicht `Strict`, sonst bricht das Öffnen per Link und Share Target).
- **SSRF:** Jeder Abruf fremder URLs geht durch die zentrale Abruf-Funktion mit IP-Prüfung nach DNS-Auflösung, festgelegter IP und einzeln geprüften Weiterleitungen. Interne Adressen nur mit `ALLOW_PRIVATE_URLS=true`. Bookmarks auf interne Adressen dürfen trotzdem immer gespeichert werden.
- Alle fremden Eingaben begrenzen (HTML 1 MB, Bild 5 MB + Pixel-Limit, SVG ohne externe Ressourcen, Import 20 MB / 50 000 Bookmarks / 10 000 Ordner).
- Fremdes HTML (Seiten, Importdateien) vor dem Parsen mit `meta::nesting_within` prüfen: html5ever braucht bei tiefer Verschachtelung quadratische Zeit, rekursiver Code würde den Stack sprengen. Von Seiten nur den Kopf (bis `<body`) parsen.
- Rechenintensive Arbeit nur über `worker::run_limited` (Platz bleibt belegt, bis der Thread fertig ist).
- `/share` darf nichts automatisch auslösen (keine Vorschau, kein Speichern): Fremde Seiten können dorthin navigieren.
- Datenordner 700, Dateien 600 (`umask 077` im Container): Die Datenbank enthält die 2FA-Geheimnisse.
- Migrationen sind nach dem ersten Release unveränderlich, Änderungen immer als neue Migration.
- Strikte CSP, kein Inline-Skript, kein `{@html}` im Frontend. Bilder nur vom eigenen Server ausliefern, nie SVG.
- Titel und URLs stammen von fremden Seiten: im Frontend nur als Text ausgeben, nie als HTML. Links nur mit der vom Server geprüften URL und `rel="noopener noreferrer"`.
- Bilder werden erst unter temporärem Namen geschrieben und nur übernommen, wenn das Ergebnis gespeichert wurde (Bookmark nicht inzwischen gelöscht/geändert). Abrufe haben eine Gesamtfrist (30 s), Bildverarbeitung läuft begrenzt (2 gleichzeitig, 10 s). Nach 3 abgebrochenen Versuchen: `failed`.

## Technik

- Backend: Rust, Axum, SQLite über `tokio-rusqlite` (eine Verbindung, WAL), `rusqlite_migration`, `reqwest` + `rustls`, `scraper`, `image`, `resvg`, `totp-rs`, `tracing`
- Frontend: Svelte 5 + Vite + TypeScript als SPA (ohne SvelteKit), uFuzzy, einfaches CSS. PWA ohne Plugin: `web/public/manifest.webmanifest` und eigener `web/public/sw.js`, der nur `/assets/*` cacht (nie API oder Bilder). Bei Änderungen am Service Worker den Cache-Namen hochzählen.
- Drag & Drop selbst geschrieben (`web/src/lib/drag.svelte.ts`): Pointer Events, Touch nach langem Drücken, Ablageziele per `data-drop` (Ordner-ID, `none` = Unsortiert, `root` = oberste Ebene, `fav` = Favoriten). Ordnerzeilen haben zusätzlich `data-reorder`: Beim Ziehen eines Ordners bedeutet der obere/untere Rand (30 %) „davor“/„danach“, die Mitte „hinein“; aufgeklappte Ordner nur „davor“. Natives Ziehen innerhalb der Seite ist unterbunden.
- Kontextmenü (`menu.svelte.ts`, `ContextMenu.svelte`): Rechtsklick oder ⋯-Knopf, am Handy als Blatt von unten. Langes Drücken bleibt Ziehen. Mehrfachauswahl (`selection.svelte.ts`) entweder Bookmarks oder Ordner, Start über „Auswählen“ im Menü oder (nur Maus) über den Kreis, der beim Überfahren eines Bookmarks oben links erscheint (Strg-Klick bleibt „neuer Tab“).
- Sammelaktionen über `POST /api/bookmarks/bulk`, `/api/folders/bulk-delete`, `/api/folders/merge`, jeweils eine Transaktion. Zusammenführen vereint gleichnamige Unterordner wie der Import.
- Ordner-Symbole: feste Auswahl aus Lucide (`web/src/lib/folderIcons.ts`, `lucide` nur als Dev-Abhängigkeit, einzeln importiert). In der DB steht nur der Name (`[a-z0-9-]`), Darstellung per `<svelte:element>` ohne `{@html}`. Unbekannte Namen zeigen den Standard-Ordner.
- Farben: ausschliesslich Catppuccin, Latte für hell, Mocha für dunkel (https://catppuccin.com/palette/, Rollen nach dem Styleguide). In `app.css` stehen die Palettenwerte einmal als `--ctp-*: light-dark(Latte, Mocha)`, alles andere verweist darauf; keine `prefers-color-scheme`-Abfragen, sonst greift die erzwungene Darstellung nicht. Transparenz nur als `color-mix(..., transparent)` einer Palettenfarbe. Akzent = Mauve, Schatten/Abdunkelung = Mocha Crust, Fläche hinter Favicons = Latte Base. Platzhalter ohne Bild bekommen je Hostname eine Akzentfarbe der Palette (`Thumb.svelte`). Die PNG-Icons sind aus `web/public/icon.svg` gerendert.
- Darstellung (`theme.svelte.ts`): Knopf neben Import/Export wechselt System → Hell → Dunkel, gespeichert als `sebo.theme`, Standard System. Erzwungen über `data-theme` auf `<html>` (setzt `color-scheme`), angewendet in `main.ts` vor dem Einhängen der App, passt auch `theme-color` an.
- Ordner-Farben: feste Palette (`folderColors.ts`, Werte als `--folder-*` in `app.css`, je eine Catppuccin-Farbe), in der DB nur der Schlüssel, ohne Farbe = Akzentfarbe. In Mocha haben alle mindestens 3:1 Kontrast gegen die Seitenleiste (auch ausgewählt und Ablage-Markierung); in Latte erreichen die hellen Töne das auf keinem Latte-Hintergrund. Die Palette hat Vorrang vor der Kontrastregel (keine abgedunkelten Farben ausserhalb von Latte). Auswahl- und Ablage-Markierung in Latte deshalb dezent halten.
- Ordner höchstens 32 Ebenen tief (`library::MAX_FOLDER_LEVELS` = Import-Grenze), geprüft beim Anlegen, Verschieben, Sortieren und Zusammenführen. Begrenzt die Rekursion beim Zusammenführen und hält den Export vollständig.
- Ordner-Reihenfolge: `folders.position` je Ebene, bei Gleichstand nach Namen (bestehende Ordner haben alle 0). Neue, importierte und per Bearbeiten verschobene Ordner kommen ans Ende. Sortieren über `POST /api/folders/order` mit der ganzen Ebene.
- Routen: `/` = Favoriten (Startseite), `/alle`, `/unsortiert` (eigenes), `/g/<id>` (Unsortiert einer Gruppe), `/f/<id>`.
- Besitz: Ordner und Bookmarks gehören genau einem Benutzer (`user_id`) oder einer Gruppe (`group_id`), per `CHECK` in der DB erzwungen. Im Backend `Space` und `Place { folder_id, group_id }` (`group_id` nur ohne Ordner), im Frontend `Place` aus `api.ts` mit den Helfern in `library.ts` (`placeKey`, `samePlace`, `placeName` …). Wechselt ein Ordner den Bereich, wandert der ganze Teilbaum mit; danach `prune_favorites`.
- Favoriten pro Benutzer (Tabelle `favorites`), nicht mehr als Spalte.
- Frontend-Baum: Oberste Ebene der eigenen Ordner unter `null`, die einer Gruppe unter `rootKey(gruppe)` (= `-gruppe`). Ablageziel `data-drop="g:<id>"` = Unsortiert bzw. oberste Ebene der Gruppe. Export: jede Gruppe als oberster Ordner, Import nur in den eigenen Bereich. Zusammenführen nur innerhalb eines Bereichs.
- Gruppierte Ansicht (Umschalter in der Werkzeugleiste, Standard aus, gespeichert als `sebo.grouped`): Abschnitte je Ordner in Baumreihenfolge, erst eigene Ordner und eigenes Unsortiert, dann je Gruppe ihre Ordner und ihr Unsortiert (`library::groupByFolder`). In einem Ordner zeigt sie auch alle Unterordner. Die gruppierte Reihenfolge ist `visible`, damit Bereichsauswahl und „Alle“ passen. Schrittweises Rendern zählt über alle Abschnitte.
- Lange Listen werden schrittweise gerendert (`BookmarkView`, 150 pro Schritt). Nicht wieder alles auf einmal rendern, das kostet bei 5000 Bookmarks ein Vielfaches an Speicher.
- API-Typen werden mit `ts-rs` aus Rust erzeugt (`cargo test` schreibt sie nach `web/src/lib/bindings/`), nicht von Hand pflegen. Die CI prüft, dass sie aktuell sind. ts-rs ist nur Dev-Abhängigkeit (`cfg_attr(test, ...)`).
- Frontend wird mit `rust-embed` in das Programm eingebettet
- Bildabruf läuft im Hintergrund über `meta_status` in der DB (max. 4 parallel), übersteht Neustarts. Status `skipped` = interne Adresse, nicht abgerufen.
- Fremde URLs nur über `net::Fetcher` abrufen (SSRF-Schutz), nie direkt mit reqwest. TLS: rustls mit `ring` und `webpki-roots`.
- Test mit echtem Internet: `cargo test -- --ignored`
- Frontend-Logik (`library.ts`, `dropTarget.ts`, `qr.ts`): `npm test` in `web/` (Node führt TypeScript direkt aus, keine Test-Abhängigkeit). Reine Logik deshalb in `.ts`-Dateien ohne Runes halten.
- End-to-End im Browser (Registrierung, Gruppen, Einladungen, Konto, Handy-Ansicht): `npm run e2e` in `web/` nach `npm run build`, braucht Playwright global.
- Alle persistenten Daten liegen unter `/data` (ein Volume): `app.db`, `images/`, `backups/` (täglich `sebo-JJJJMMTT.db`, 7 Stände, `backup.rs`)
- Import/Export: `netscape.rs` (Parser und Export), `library::import` (eine Transaktion, gleichnamige Ordner zusammenführen, doppelte URLs überspringen)
- gzip nur für die Bibliotheks-API und statische Dateien, nicht für `/api/auth/*` (keine Geheimnisse neben reflektierten Daten komprimieren)
- Container: Alpine, Entrypoint setzt Rechte für `PUID`/`PGID` (Standard 99/100) und wechselt per `su-exec`. Die CLI-Befehle sind Symlinks auf `docker/sebo-as-user` (läuft ebenfalls als PUID:PGID). Muss mit `--read-only --cap-drop=ALL --cap-add=CHOWN,SETUID,SETGID --security-opt=no-new-privileges` laufen (so im Unraid-Template `unraid/sebo.xml`). Die CI prüft das mit `.github/scripts/smoke-test.sh`.
- Basis-Images im Dockerfile per Digest, Dependabot aktualisiert sie.
- Nur amd64, Image-Tags nach Semver über GitHub-Releases. Das Unraid-Template nutzt `latest` und aktualisiert automatisch, auch auf neue Hauptversionen. Inkompatible Änderungen (Datenformat, Umgebungsvariablen, Volume) trotzdem nur mit neuer Hauptversion und in den Release-Notizen beschreiben.
- Kein Subpath-Betrieb

## Bewusste Entscheidungen

- Nicht umgesetzt: Verschlüsselung der Daten, Admin-Oberfläche, Rollen in Gruppen, Live-Synchronisation zwischen Gruppenmitgliedern, iOS-Kurzbefehle mit API-Token, arm64-Image, manuelle Sortierung von Bookmarks, Offline-Modus, Subpath-Betrieb. Lange Listen werden schrittweise gerendert statt virtuell gescrollt.
- 2.0 ist ein Neustart ohne Altlasten: kein Code und keine Prüfung für Daten aus 1.x, die Migrationen beginnen bei `001_schema.sql` (unveränderlich ab dem Release 2.0). Den Umzug beschreiben nur die Release-Notizen. Allgemein gilt: Eine Datenbank mit höherer Version als bekannt wird nicht angefasst.
- Beim Start löscht `library::remove_orphan_images` Bilddateien ohne Bookmark und liegengebliebene `*.new` (vor dem Start des Abrufs).
- `add-user`, `reset-2fa` und `reset-password` zeigen QR-Code bzw. lesen das Passwort in der Konsole des Befehls (zweimal verdeckt im Terminal, sonst eine Zeile von stdin), nie im Log.
- Sitzungen laufen nach 30 Tagen ohne Nutzung ab. Alle abmelden: Passwort ändern, TOTP neu einrichten, `reset-password` oder `reset-2fa`.
- Wiederherstellungscodes: Crockford-Base32, 12 Zeichen, O/0 und I/L/1 werden bei der Eingabe korrigiert.
- rustls mit `ring` + `webpki-roots` (aws-lc-rs bräuchte CMake/NASM im Build).
- Status `skipped` = interne Adresse, gespeichert, aber nicht abgerufen. `title_auto` = Titel darf vom Abruf ersetzt werden; leerer Titel setzt sofort den Hostnamen.
- Import führt gleichnamige Ordner an gleicher Stelle zusammen und überspringt doppelte URLs, damit ein zweiter Import nichts verdoppelt. Nicht-UTF-8-Dateien werden als Windows-1252 gelesen.
- Favoriten, Ordner-Symbole und -Farben gehen beim Netscape-Export verloren (das Format hat keine Felder dafür). Die Ordner-Reihenfolge bleibt erhalten, auch beim Import.
- Ein reiner Favoriten-Wechsel oder Sammel-Verschieben ändert `updated_at` nicht, sonst laden alle Vorschaubilder neu (`?v=updated_at`).

## Leistung

- Richtwerte (Release-Build, 10 000 Bookmarks): 17–21 MB RAM, Import 0,1 s, `GET /api/library` 36 ms und 133 KB gzip, Frontend ~33 MB JS-Speicher bei 5000 Bookmarks. Bei Änderungen nicht deutlich verschlechtern.
- `GET /api/library` hat einen ETag; das Frontend schickt ihn beim Nachfragen (`If-None-Match`) und bekommt bei unveränderten Daten 304. Die Antwort bleibt `no-store`.
- Tokio mit 2–4 Arbeits-Threads, unabhängig von der Kernzahl des Servers.
- Vorschaubilder werden vor dem Verkleinern auf das Kartenformat 1,91:1 zugeschnitten (spart RAM beim Skalieren und Speicherplatz). Ändert sich das Kartenformat im Frontend, `CARD_RATIO` in `images.rs` anpassen.
- Der Hintergrund-Abruf füllt freie Plätze sofort nach (kein Warten auf ganze Stapel).

## Dokumentation

- `README.md`: Funktionsbeschreibung und Installation auf Unraid, für das GitHub-Repo. Bei neuen Funktionen oder Umgebungsvariablen aktualisieren.
- Lizenz: AGPL-3.0-only. Die Oberfläche muss einen sichtbaren Link zum Quellcode (GitHub-Repo) enthalten (AGPL §13).

## Entwicklung

- Aufbau: Rust-Backend im Projektwurzelverzeichnis (`src/`), Svelte-Frontend in `web/`, Docker-Dateien in `docker/`.
- Backend starten: `cargo run` (Daten landen dank `.cargo/config.toml` in `./data`).
- Frontend mit Hot Reload: `cd web && npm run dev`, leitet `/api` an `127.0.0.1:8080` weiter.
- Vor jedem Commit: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo deny check`, in `web/`: `npm run check` und `npm test`.
- TypeScript bleibt auf Version 6, bis `svelte-check` TypeScript 7 ohne Umwege unterstützt.
- Updates kommen über Dependabot. Release: Tag `vX.Y.Z` pushen, GitHub Actions baut und veröffentlicht das Image.
