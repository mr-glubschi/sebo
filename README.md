# SEBO

**S**elf-hosted **Bo**okmarks

Eine schlanke, selbst gehostete Bookmark-Verwaltung für Unraid. Bookmarks erscheinen als Karten mit Vorschaubild, sind in Ordnern organisiert, lassen sich als Favorit markieren und per Drag & Drop speichern. Mehrere Benutzer können sich einen Container teilen und gemeinsame Gruppen anlegen. Nicht mehr und nicht weniger.

## Funktionen

- **Mehrere Benutzer**: Anmeldung mit Benutzername, Passwort und Code aus einer Authenticator-App (TOTP), dazu Wiederherstellungscodes. Die Zwei-Faktor-Authentifizierung ist Pflicht. Jeder sieht nur seine eigenen Bookmarks und die seiner Gruppen.
- **Gruppen**: gemeinsame Bereiche mit eigenen Ordnern und Links, siehe [Gruppen](#gruppen)
- **Konto selbst verwalten**: Benutzername und Passwort ändern, Zwei-Faktor neu einrichten (neue App, neue Wiederherstellungscodes), Konto löschen
- **Bookmarks per Drag & Drop speichern**: Link aus einem anderen Tab, der Adressleiste oder der Lesezeichenleiste auf die Seite ziehen. Auf einem Ordner in der Seitenleiste abgelegt, landet er direkt dort. Mehrere Links auf einmal gehen auch.
- **Manuell hinzufügen**: über „Hinzufügen“ Adresse, Name und Ordner eingeben. Der Titel der Seite wird vorgeschlagen, ein Hinweis erscheint, wenn die Adresse schon gespeichert ist.
- **Vorschaubilder**: das Vorschaubild der Webseite (`og:image`), sonst das Favicon, sonst ein farbiger Anfangsbuchstabe
- **Drei Ansichten**: Karten, Liste und Kompakt, sortiert nach Name oder Datum. Ansicht und Sortierung merkt sich der Browser.
- **Favoriten**: Bookmarks als Favorit markieren. Die Favoriten sind die Startseite; „Alle Bookmarks“ liegt unter `/alle`. Jeder Benutzer hat eigene Favoriten, auch für Links in Gruppen.
- **Nach Ordnern gruppiert**: Ein Knopf neben der Ansichtswahl zeigt alle Bookmarks in Abschnitten pro Ordner, in der Reihenfolge der Seitenleiste: erst die eigenen Ordner und das eigene Unsortiert, dann jede Gruppe. In einem Ordner kommen so auch alle Unterordner mit. Funktioniert auch mit Suche und Favoriten.
- **Ordner und Unterordner**: bis zu 32 Ebenen tief, jeweils mit eigenem Symbol und eigener Farbe. Die Reihenfolge bestimmst du selbst: Ordner an den oberen oder unteren Rand eines anderen Ordners ziehen, neue Ordner kommen ans Ende. Bookmarks und Ordner mit der Maus auf einen Ordner ziehen, am Handy lange drücken und ziehen, oder über „Verschieben nach …“. Ein Unterordner kommt auf die oberste Ebene, indem man ihn auf „Hierher: oberste Ebene“ über dem Ordnerbaum zieht.
- **Kontextmenü**: Rechtsklick (oder der ⋯-Knopf, am Handy) auf ein Bookmark oder einen Ordner bietet die wichtigsten Aktionen: öffnen, bearbeiten, als Favorit markieren, verschieben, Link kopieren, löschen.
- **Mehrfachauswahl**: Mit der Maus den Kreis anklicken, der beim Überfahren eines Bookmarks oben links erscheint, oder im Kontextmenü „Auswählen“ wählen. Dann weitere Einträge anklicken bzw. antippen (Umschalt-Klick wählt einen Bereich). Ausgewählte Bookmarks lassen sich gemeinsam verschieben, als Favorit markieren oder löschen, ausgewählte Ordner gemeinsam verschieben, löschen oder zusammenführen.
- **Live-Suche**: unscharfe Suche nach Name und Domain, Treffer erscheinen beim Tippen. Tippfehler und Umlaute sind kein Problem („arzte“ findet „Ärzte“). Taste `/` springt ins Suchfeld, Enter öffnet den ersten Treffer.
- **Import und Export**: im HTML-Format, das alle Browser und Raindrop beherrschen. Ordner bleiben erhalten, doppelte Adressen werden übersprungen. Der Import landet immer in den eigenen Ordnern, der Export enthält jede Gruppe als eigenen Ordner. Favoriten, Ordner-Symbole und -Farben kennt das Format nicht, sie gehen beim Export verloren.
- **Handy-tauglich**: als Web-App installierbar; unter Android Links direkt über „Teilen“ speichern
- **Automatische Sicherung**: tägliche Kopie der Datenbank, die letzten 7 Tage werden aufbewahrt
- **Hell und dunkel**: Farben nach [Catppuccin](https://catppuccin.com/) (Latte hell, Mocha dunkel). Der Knopf neben „Exportieren“ wechselt zwischen System, Hell und Dunkel; Standard ist System. Die Wahl merkt sich der Browser.

Gespeichert werden nur Titel, URL und Vorschaubilder, keine Seiteninhalte. Die Bilder liefert SEBO selbst aus, fremde Seiten erfahren also nicht, wann du deine Bookmarks ansiehst.

### Wer kann was sehen?

Jeder Benutzer sieht nur seine eigenen Ordner und Links und die der Gruppen, in denen er Mitglied ist. SEBO verschlüsselt die Daten aber nicht: **Wer den Server betreibt, kann alle Links aller Benutzer lesen** (in der Datenbank, den Sicherungen und den Vorschaubildern). So machen es auch andere selbst gehostete Bookmark-Verwaltungen wie linkding oder Linkwarden. Leg dir nur auf einem SEBO ein Konto an, dessen Betreiber du vertraust.

## Gruppen

Eine Gruppe ist ein gemeinsamer Bereich mit eigenen Ordnern und Links. Sie erscheint in der Seitenleiste als eigener Abschnitt unter „Ordner“, mit einem eigenen „Unsortiert“.

- **Erstellen**: „Neue Gruppe“ in der Seitenleiste. Wer sie erstellt, ist das erste Mitglied.
- **Einladen**: über das ⋯-Menü der Gruppe, mit dem Benutzernamen. Die Rückmeldung ist immer dieselbe, auch wenn es den Namen nicht gibt. So lassen sich keine Benutzernamen ausprobieren. Ob jemand angenommen hat, siehst du an der Mitgliederliste im Einladungsdialog.
- **Einladung annehmen oder ablehnen**: Offene Einladungen stehen in der Seitenleiste. Ein Ablehnen bekommt niemand mit.
- **Gleichberechtigt**: Es gibt keinen Besitzer. Jedes Mitglied kann Ordner und Links anlegen, bearbeiten, löschen und sortieren, die Gruppe umbenennen und weitere Leute einladen. Einen Papierkorb gibt es nicht. Lade also nur Leute ein, denen du vertraust.
- **Verschieben**: Links und Ordner lassen sich zwischen den eigenen Ordnern und einer Gruppe hin- und herziehen oder über „Verschieben nach …“ verschieben. Sie werden dabei verschoben, nicht kopiert. Zusammenführen geht nur innerhalb desselben Bereichs.
- **Verlassen**: über das ⋯-Menü der Gruppe. Verlässt das letzte Mitglied die Gruppe, werden die Gruppe und alle ihre Ordner und Links endgültig gelöscht. Der Dialog weist darauf hin.
- **Aktualität**: Änderungen anderer Mitglieder erscheinen beim nächsten Laden der Seite bzw. wenn du zum Tab zurückkehrst.

## Installation auf Unraid

### 1. Container anlegen

**Mit Vorlage (empfohlen):**

1. In der Unraid-Konsole die Vorlage herunterladen:

   ```sh
   wget -O /boot/config/plugins/dockerMan/templates-user/my-sebo.xml https://raw.githubusercontent.com/mr-glubschi/sebo/main/unraid/sebo.xml
   ```

2. **Docker → Add Container** öffnen und bei **Template** „sebo“ auswählen.
3. Bei Bedarf Port und Datenpfad anpassen. **Registrierung** auf `true` stellen, wenn sich andere selbst ein Konto anlegen sollen (siehe unten).
4. **Apply** klicken.

Die Vorlage setzt bereits die empfohlenen Sicherheitsoptionen (siehe unten).

**Von Hand:** **Docker → Add Container** öffnen und folgende Werte eintragen:

| Feld | Wert |
|---|---|
| Name | `sebo` |
| Repository | `ghcr.io/mr-glubschi/sebo:latest` |
| Network Type | `bridge` |
| Port | Container `8080` → Host z. B. `8080` |
| Pfad | Container `/data` → Host `/mnt/user/appdata/sebo` |
| Variable `TZ` | `Europe/Berlin` |
| Extra Parameters | `--security-opt=no-new-privileges --cap-drop=ALL --cap-add=CHOWN --cap-add=SETUID --cap-add=SETGID --read-only --tmpfs=/tmp --memory=512m --pids-limit=256` |

Die Extra Parameters härten den Container: Er darf keine zusätzlichen Rechte erlangen, hat nur die drei Fähigkeiten, die er zum Start braucht (Rechte auf `/data` setzen und auf den Benutzer `PUID`/`PGID` wechseln), kann außerhalb von `/data` nichts schreiben und höchstens 512 MB Arbeitsspeicher belegen (im Alltag braucht SEBO nur einen Bruchteil davon). SEBO selbst läuft nie als root.

### 2. Ersten Benutzer anlegen

In der Unraid-Konsole ausführen (Name: 3–32 Zeichen aus Kleinbuchstaben, Ziffern und `. _ -`):

```sh
docker exec -it sebo add-user anna
```

1. Das Passwort zweimal eingeben (mindestens 12 Zeichen).
2. In der Konsole erscheint ein QR-Code. Diesen mit einer Authenticator-App scannen (z. B. Aegis, 2FAS, Google Authenticator, 1Password). Wird der QR-Code verzerrt angezeigt, steht darunter die `otpauth://`-Adresse zum manuellen Eintragen.
3. Die Weboberfläche öffnen (`http://<unraid-ip>:8080`), mit Benutzername, Passwort und dem Code aus der App anmelden.
4. Die angezeigten **Wiederherstellungscodes** sicher aufbewahren. Mit ihnen kommst du rein, falls das Handy verloren geht.

Der QR-Code steht nur in der Konsole des Befehls, nicht im Log des Containers.

### Selbst registrieren (optional)

Mit `REGISTRATION=true` erscheint auf der Anmeldeseite „Konto erstellen“. Neue Benutzer wählen Namen und Passwort, scannen den QR-Code direkt im Browser und bestätigen ihn mit einem Code. Erst dann gibt es das Konto. Jeder, der die Seite erreicht, kann sich so ein Konto anlegen und damit Speicher und den Abruf von Titeln und Bildern nutzen. Schalte die Registrierung deshalb nur ein, solange du sie brauchst, oder nur, wenn SEBO nicht öffentlich erreichbar ist.

## Benutzer verwalten

Es gibt keine Admin-Oberfläche. Alles läuft über die Konsole des Containers, ein Neustart ist nie nötig:

| Befehl | Wirkung |
|---|---|
| `docker exec -it sebo add-user <name>` | Benutzer anlegen, QR-Code für die Authenticator-App erscheint in der Konsole |
| `docker exec sebo list-users` | alle Benutzer auflisten |
| `docker exec -it sebo reset-password <name>` | neues Passwort setzen, meldet alle Geräte des Benutzers ab |
| `docker exec -it sebo reset-2fa <name>` | Zwei-Faktor zurücksetzen (z. B. Handy und Wiederherstellungscodes verloren), neuer QR-Code in der Konsole, alle Geräte werden abgemeldet |
| `docker exec -it sebo delete-user <name>` | Benutzer mit allen eigenen Ordnern, Links und Bildern löschen. Gruppen, in denen er das letzte Mitglied ist, werden mitgelöscht. |

Ohne `-it` lässt sich das Passwort auch über die Eingabe übergeben, z. B. `echo 'neues-passwort' | docker exec -i sebo reset-password anna`. Es landet dann aber im Verlauf der Konsole.

Alles andere erledigt jeder Benutzer selbst unter **Konto** (Knopf mit dem Benutzernamen unten in der Seitenleiste): Benutzername ändern, Passwort ändern (meldet andere Geräte ab), Zwei-Faktor neu einrichten und Konto löschen. Jede dieser Aktionen verlangt das Passwort und einen Code. Abschalten lässt sich die Zwei-Faktor-Authentifizierung nicht.

## Umgebungsvariablen

| Variable | Pflicht | Standard | Beschreibung |
|---|---|---|---|
| `REGISTRATION` | nein | `false` | auf `true` setzen, damit sich neue Benutzer auf der Anmeldeseite selbst ein Konto erstellen können |
| `PUID` / `PGID` | nein | `99` / `100` | Benutzer und Gruppe, denen die Daten gehören |
| `TZ` | nein | `Europe/Berlin` | Zeitzone |
| `TRUST_PROXY` | nein | `false` | auf `true` setzen, wenn SEBO hinter einem Reverse Proxy läuft |
| `ALLOWED_HOSTS` | nein | – | Kommagetrennte Liste der Adressen, unter denen SEBO erreichbar ist, z. B. `sebo.example.com,192.168.1.5`. Andere werden abgewiesen (Schutz vor DNS-Rebinding). Empfohlen. |
| `ALLOW_PRIVATE_URLS` | nein | `false` | auf `true` setzen, damit SEBO auch von internen Adressen (z. B. `192.168.x.x`) Titel und Favicon abruft |
| `LOG_LEVEL` | nein | `info` | Ausführlichkeit des Logs (`error`, `warn`, `info`, `debug`) |
| `PORT` | nein | `8080` | Port im Container |

### Bookmarks auf interne Dienste

Bookmarks auf Dienste im Heimnetz (Home Assistant, Unraid-Oberfläche usw.) lassen sich immer speichern. Standardmäßig ruft SEBO von solchen Adressen aber keine Titel und Bilder ab. Das verhindert, dass jemand über SEBO Geräte in deinem Netz ansprechen kann. Wenn du auch dort automatische Favicons möchtest, setze `ALLOW_PRIVATE_URLS=true`.

Eine Lücke lässt sich nicht allgemein schließen: Eine fremde Webseite kann SEBO auf deine eigene öffentliche IP-Adresse weiterleiten. Manche Router (z. B. FRITZ!Box) antworten darauf aus dem Heimnetz mit ihrer Oberfläche. SEBO liest dabei nur Titel und Bilder, sendet nichts und kann sich nirgends anmelden. Wer das ausschließen will, schaltet am Router den Zugriff auf die Oberfläche über die öffentliche Adresse ab.

## Zugriff von außen

Die App sollte nicht direkt ins Internet gestellt werden. Für den Zugriff von unterwegs empfiehlt sich ein Reverse Proxy mit HTTPS (z. B. Nginx Proxy Manager, SWAG) oder ein VPN (z. B. WireGuard, Tailscale). Für die Installation als Web-App am Handy ist HTTPS erforderlich.

- Hinter einem Reverse Proxy `TRUST_PROXY=true` setzen.
- `ALLOWED_HOSTS` auf deine Domain (und ggf. die LAN-Adresse) setzen.
- SEBO braucht eine eigene (Sub-)Domain, z. B. `sebo.example.com`. Ein Unterpfad wie `example.com/sebo` wird nicht unterstützt.

## Updates

- `latest` (Standard in der Vorlage) bekommt immer die neueste Version, auch neue Hauptversionen. Lies vor einem Update auf eine neue Hauptversion (z. B. 2.0) die Release-Notizen, dort stehen nötige Anpassungen.
- `:2` bekommt nur Updates ohne inkompatible Änderungen. Für feste Versionen `:2.0.0` oder `:2.0` verwenden.
- Vor jeder Änderung an der Datenbankstruktur legt SEBO automatisch eine Sicherung an. Ein Wechsel auf eine ältere Version wird nicht unterstützt. Spiele dafür die Sicherung von vor dem Update ein.

## Backup

Alle Daten liegen im Ordner `/mnt/user/appdata/sebo`:

- `app.db`: Benutzer, Gruppen, Bookmarks, Ordner und Einstellungen
- `images/`: Vorschaubilder und Favicons
- `backups/`: tägliche Sicherungen der Datenbank als `sebo-JJJJMMTT.db` (die letzten 7, Datum in UTC), dazu Sicherungen vor Datenbank-Updates

Die Datenbank und die Sicherungen enthalten die 2FA-Geheimnisse aller Benutzer. SEBO macht den Ordner deshalb nur für den eigenen Benutzer (`PUID`) lesbar. Gib `appdata/sebo` nicht per SMB frei und bewahre Kopien sicher auf.

Die Dateien in `backups/` sind immer in sich stimmig und lassen sich auch im laufenden Betrieb sicher kopieren. Vorschaubilder sind nicht enthalten, SEBO lädt sie bei Bedarf neu („Titel und Bilder neu laden“). Zusätzlich lässt sich jederzeit ein HTML-Export über die Weboberfläche erstellen.

**Sicherung einspielen:** Container stoppen, `app.db` durch die gewünschte Sicherung ersetzen (umbenennen in `app.db`), die Dateien `app.db-wal` und `app.db-shm` löschen, falls vorhanden, Container starten.

## Am Handy

- **Android (Chrome):** SEBO über HTTPS öffnen, im Menü „Zum Startbildschirm hinzufügen“ bzw. „App installieren“. Danach erscheint SEBO im „Teilen“-Menü anderer Apps: Link teilen, SEBO wählen, Ordner aussuchen, speichern.
- **iPhone (Safari):** „Teilen“ → „Zum Home-Bildschirm“. iOS unterstützt kein Teilen an Web-Apps. Link kopieren und im „Hinzufügen“-Dialog mit dem Einfügen-Knopf übernehmen. Die installierte Web-App hat eigene Cookies, du meldest dich dort einmal neu an.
- Zum Verschieben ein Bookmark oder einen Ordner lange drücken und auf einen Ordner im Menü ziehen. Ordner lassen sich so auch umsortieren: an den oberen oder unteren Rand eines anderen Ordners ziehen.
- Der ⋯-Knopf auf Karten und Ordnern öffnet das Menü mit allen Aktionen, darunter „Auswählen“ für die Mehrfachauswahl.

## Lizenz

SEBO steht unter der [GNU Affero General Public License v3.0](LICENSE). Du darfst SEBO frei nutzen, verändern und weitergeben. Wer eine veränderte Version weitergibt oder als Webdienst für andere betreibt, muss den geänderten Quellcode unter derselben Lizenz zugänglich machen.

Die Ordner-Symbole stammen aus [Lucide](https://lucide.dev) (ISC-Lizenz, siehe `web/public/licenses/lucide.txt`).
