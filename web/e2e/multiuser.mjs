// End-to-End-Test für Mehrbenutzer und Gruppen. Start über `./run.sh`
// (bzw. `npm run e2e`), Bildschirmfotos landen im Ordner aus dem ersten Argument.

import { createHmac } from "node:crypto";
import { createRequire } from "node:module";
const require = createRequire(process.env.NODE_PATH + "/");
const { chromium } = require("playwright");

const BASE = "http://127.0.0.1:8099";
const OUT = process.argv[2];
const PW = "ein-langes-passwort";

function base32(s) {
  const a = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = "";
  for (const c of s.replace(/[\s=]/g, "").toUpperCase()) bits += a.indexOf(c).toString(2).padStart(5, "0");
  const bytes = [];
  for (let i = 0; i + 8 <= bits.length; i += 8) bytes.push(parseInt(bits.slice(i, i + 8), 2));
  return Buffer.from(bytes);
}
function totp(secret, offset = 0) {
  const step = Math.floor(Date.now() / 1000 / 30) + offset;
  const buf = Buffer.alloc(8);
  buf.writeBigUInt64BE(BigInt(step));
  const h = createHmac("sha1", base32(secret)).update(buf).digest();
  const o = h[h.length - 1] & 15;
  return String(((h.readUInt32BE(o) & 0x7fffffff) % 1e6)).padStart(6, "0");
}
const check = (cond, msg) => {
  if (!cond) throw new Error("FEHLER: " + msg);
  console.log("ok  " + msg);
};

async function register(page, typed, expected) {
  await page.goto(BASE + "/");
  await page.getByRole("button", { name: "Konto erstellen" }).click();
  const name = page.getByLabel("Benutzername");
  await name.pressSequentially(typed);
  check((await name.inputValue()) === expected, `Benutzername beim Tippen klein: ${typed} → ${expected}`);
  await page.getByLabel(/^Passwort \(mindestens/).fill(PW);
  await page.getByLabel("Passwort wiederholen").fill(PW);
  await page.getByRole("button", { name: "Weiter" }).click();
  await page.getByRole("img", { name: "QR-Code für die Authenticator-App" }).waitFor();
  const path = await page.locator("svg[aria-label='QR-Code für die Authenticator-App'] path").getAttribute("d");
  check(path && path.length > 100, "QR-Code als SVG gezeichnet");
  await page.getByText("QR-Code lässt sich nicht scannen?").click();
  const secret = (await page.locator("details code").innerText()).replace(/\s/g, "");
  check(/^[A-Z2-7]{16,}$/.test(secret), "Geheimnis zum Abtippen angezeigt");
  // Falscher Code zuerst.
  await page.getByLabel("Code aus der App").fill("000000");
  await page.getByRole("button", { name: "Konto erstellen" }).click();
  await page.getByRole("alert").waitFor();
  check(true, "falscher Code abgewiesen: " + (await page.getByRole("alert").innerText()));
  await page.getByLabel("Code aus der App").fill(totp(secret));
  await page.getByRole("button", { name: "Konto erstellen" }).click();
  await page.getByRole("heading", { name: "Wiederherstellungscodes" }).waitFor();
  const codes = await page.locator("ol code").allInnerTexts();
  check(codes.length >= 8, `${codes.length} Wiederherstellungscodes`);
  await page.getByLabel("Ich habe die Codes gesichert.").check();
  await page.getByRole("button", { name: "Weiter" }).click();
  await page.locator(".username", { hasText: expected }).waitFor({ state: "attached" });
  check(true, `angemeldet als ${expected}`);
  return { secret, codes };
}

const browser = await chromium.launch();
const anna = await (await browser.newContext({ viewport: { width: 1280, height: 860 } })).newPage();
const ben = await (await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })).newPage();
const errors = [];
for (const p of [anna, ben]) {
  p.on("pageerror", (e) => errors.push(e.message));
  // Absichtlich falsche Eingaben (401/409) sind erwartet, alles andere nicht.
  p.on("console", (m) => m.type() === "error" && !/status of (401|409)/.test(m.text()) && errors.push(m.text()));
}

// Login-Seite mit Registrierungsknopf
await anna.goto(BASE + "/");
await anna.screenshot({ path: OUT + "/01-login.png" });
const a = await register(anna, "Anna", "anna");
await anna.screenshot({ path: OUT + "/02-home.png" });

// Doppelter Name wird abgewiesen
const ctx3 = await browser.newContext();
const eve = await ctx3.newPage();
await eve.goto(BASE + "/");
await eve.getByRole("button", { name: "Konto erstellen" }).click();
await eve.getByLabel("Benutzername").fill("anna");
await eve.getByLabel(/^Passwort \(mindestens/).fill(PW);
await eve.getByLabel("Passwort wiederholen").fill(PW);
await eve.getByRole("button", { name: "Weiter" }).click();
await eve.getByRole("alert").waitFor();
check(/vergeben|existiert/i.test(await eve.getByRole("alert").innerText()), "vergebener Name abgewiesen: " + (await eve.getByRole("alert").innerText()));

// Gruppe anlegen
await anna.getByRole("button", { name: "Neue Gruppe" }).click();
await anna.getByLabel("Name").fill("Familie");
await anna.getByRole("button", { name: "Erstellen" }).click();
await anna.waitForURL(/\/g\/\d+$/);
const groupId = Number(anna.url().split("/").pop());
check(true, `Gruppe erstellt, Ansicht ${anna.url()}`);

// Bookmark in der Gruppe (Unsortiert der Gruppe vorausgewählt)
await anna.getByRole("button", { name: "Hinzufügen", exact: true }).click();
await anna.getByLabel("Adresse").fill("https://ferien.example/");
await anna.getByLabel("Titel").fill("Ferienhaus");
const selected = await anna.locator("dialog select").evaluate((s) => s.options[s.selectedIndex].text.trim());
check(selected === "Familie: Unsortiert", "Vorauswahl im Dialog: " + selected);
await anna.locator("dialog button[type=submit]").click();
await anna.getByText("Ferienhaus").first().waitFor();
check(true, "Bookmark in Gruppe gespeichert");

// Eigener Ordner + eigenes Bookmark
await anna.getByRole("button", { name: "Neuer Ordner", exact: true }).click();
await anna.getByLabel("Name").fill("Privat");
await anna.locator("dialog button[type=submit]").click();
await anna.locator("aside").getByText("Privat").waitFor();

// Ben registrieren (Handy)
const b = await register(ben, "BEN", "ben");
await ben.screenshot({ path: OUT + "/03-ben-mobile.png" });

// Einladung: unbekannter Name und Ben, gleiche Rückmeldung
async function invite(name) {
  await anna.getByRole("button", { name: "Aktionen für Gruppe Familie" }).first().click();
  await anna.getByRole("menuitem", { name: "Einladen …" }).click();
  await anna.getByLabel("Benutzername").fill(name);
  await anna.getByRole("button", { name: "Einladen", exact: true }).click();
  const toast = anna.getByText(`Einladung an „${name}“`).last();
  await toast.waitFor();
  return (await toast.innerText()).replace(name, "<name>");
}
const t1 = await invite("niemand");
await anna.waitForTimeout(300);
const t2 = await invite("ben");
check(t1 === t2, `gleiche Rückmeldung für unbekannten und bekannten Namen: „${t1}“`);

// Ben sieht Einladung im Menü (Handy) und nimmt an
await ben.reload();
await ben.getByRole("button", { name: "Menü" }).click();
await ben.getByText("lädt dich in").waitFor();
check((await ben.getByText("lädt dich in").innerText()).includes("anna"), "Einladung zeigt Einladende");
await ben.waitForTimeout(600); await ben.screenshot({ path: OUT + "/04-ben-einladung.png" });
await ben.getByRole("button", { name: "Annehmen" }).click();
await ben.getByRole("button", { name: "Aktionen für Gruppe Familie" }).waitFor();
await ben.locator("#sidebar a[href=\"/alle\"]").click();
await ben.getByText("Ferienhaus").first().waitFor();
check(true, "Ben sieht das Gruppen-Bookmark unter Alle");
check(!(await ben.getByText("Privat").count()), "Ben sieht Annas eigenen Ordner nicht");

// Anna: Bookmark aus der Gruppe in den eigenen Ordner ziehen (Desktop-Ziehen)
await anna.goto(BASE + "/g/" + groupId);
const card = anna.getByText("Ferienhaus").first();
await card.waitFor();
const target = anna.locator("aside [data-drop]").filter({ hasText: "Privat" }).first();
const cb = await card.boundingBox();
const tb = await target.boundingBox();
await anna.mouse.move(cb.x + cb.width / 2, cb.y + cb.height / 2);
await anna.mouse.down();
await anna.mouse.move(cb.x + 30, cb.y + 30, { steps: 5 });
await anna.mouse.move(tb.x + tb.width / 2, tb.y + tb.height / 2, { steps: 10 });
await anna.mouse.up();
await anna.waitForTimeout(800);
const lib = await anna.evaluate(() => fetch("/api/library").then((r) => r.json()));
const moved = lib.bookmarks.find((x) => x.title === "Ferienhaus");
check(moved.group_id === null && moved.folder_id !== null, "per Ziehen aus der Gruppe in eigenen Ordner verschoben");
// und zurück per Verschieben-Dialog
await anna.goto(BASE + "/alle");
await anna.getByText("Ferienhaus").first().click({ button: "right" });
await anna.getByRole("menuitem", { name: "Verschieben nach …" }).click();
await anna.locator("dialog select").selectOption({ label: "Familie: Unsortiert" });
await anna.locator("dialog button[type=submit]").click();
await anna.waitForTimeout(500);
const lib2 = await anna.evaluate(() => fetch("/api/library").then((r) => r.json()));
check(lib2.bookmarks.find((x) => x.title === "Ferienhaus").group_id === groupId, "per Dialog zurück in die Gruppe verschoben");

await ben.reload();
await ben.getByRole("button", { name: "Menü" }).click();
await ben.waitForTimeout(600);
await ben.screenshot({ path: OUT + "/04b-ben-gruppe.png" });
// Ben verlässt: normale Meldung
await ben.reload();
await ben.getByRole("button", { name: "Menü" }).click();
await ben.getByRole("button", { name: "Aktionen für Gruppe Familie" }).first().click();
await ben.getByRole("menuitem", { name: "Gruppe verlassen" }).click();
const benMsg = await ben.locator("dialog p").first().innerText();
check(!benMsg.includes("letzte Mitglied"), "Verlassen mit anderen Mitgliedern: " + benMsg.slice(0, 60) + "…");
await ben.waitForTimeout(300); await ben.screenshot({ path: OUT + "/05-ben-verlassen.png" });
await ben.getByRole("button", { name: "Verlassen", exact: true }).click();
await ben.waitForTimeout(500);
check(!(await ben.getByText("Ferienhaus").count()), "Ben sieht nach dem Verlassen nichts mehr");

// Konto löschen bei Anna nennt die Gruppe, in der sie letztes Mitglied ist
await anna.reload();
await anna.getByRole("button", { name: /^Konto: / }).click();
await anna.getByRole("button", { name: "Konto löschen" }).click();
const warn = await anna.locator("dialog .warning").innerText();
check(warn.includes("Familie"), "Konto-löschen-Dialog nennt mitgelöschte Gruppe");
await anna.screenshot({ path: OUT + "/06-konto-loeschen.png" });
await anna.getByRole("button", { name: "Zurück" }).click();

// Benutzername ändern (mit Wiederherstellungscode)
await anna.getByRole("button", { name: "Benutzername ändern" }).click();
const nameInput = anna.getByLabel("Neuer Benutzername");
await nameInput.fill("");
await nameInput.pressSequentially("Anna.M");
check((await nameInput.inputValue()) === "anna.m", "neuer Name beim Tippen klein");
await anna.getByLabel("Aktuelles Passwort").fill(PW);
await anna.getByLabel("Code aus der App oder Wiederherstellungscode").fill(a.codes[0]);
await anna.getByRole("button", { name: "Ändern" }).click();
await anna.locator(".username", { hasText: "anna.m" }).waitFor();
check(true, "Benutzername geändert");

// Anna verlässt als Letzte: Warnung
await anna.getByRole("button", { name: "Aktionen für Gruppe Familie" }).first().click();
await anna.getByRole("menuitem", { name: "Gruppe verlassen" }).click();
const lastMsg = await anna.locator("dialog p").first().innerText();
check(lastMsg === "Du bist das letzte Mitglied. Die Gruppe und alle ihre Ordner und Links werden endgültig gelöscht.", "Warnung beim letzten Mitglied");
await anna.getByRole("button", { name: "Verlassen und löschen" }).click();
await anna.waitForTimeout(500);
const lib3 = await anna.evaluate(() => fetch("/api/library").then((r) => r.json()));
check(lib3.groups.length === 0 && !lib3.bookmarks.some((x) => x.title === "Ferienhaus"), "Gruppe samt Links gelöscht");

// Passwort ändern
await anna.getByRole("button", { name: /^Konto: / }).click();
await anna.getByRole("button", { name: "Passwort ändern" }).click();
await anna.getByLabel(/^Neues Passwort \(mindestens/).fill("noch-ein-langes-pw");
await anna.getByLabel("Neues Passwort wiederholen").fill("noch-ein-langes-pw");
await anna.getByLabel("Aktuelles Passwort").fill(PW);
await anna.getByLabel("Code aus der App oder Wiederherstellungscode").fill(a.codes[1]);
await anna.getByRole("button", { name: "Passwort ändern" }).click();
await anna.getByText("Passwort geändert. Andere Geräte sind abgemeldet.").waitFor();
check(true, "Passwort geändert");

// Zwei-Faktor neu einrichten
await anna.getByRole("button", { name: /^Konto: / }).click();
await anna.getByRole("button", { name: "Zwei-Faktor neu einrichten" }).click();
await anna.getByLabel("Aktuelles Passwort").fill("noch-ein-langes-pw");
await anna.getByLabel("Code aus der App oder Wiederherstellungscode").fill(a.codes[2]);
await anna.getByRole("button", { name: "Weiter" }).click();
await anna.getByText("QR-Code lässt sich nicht scannen?").click();
const newSecret = (await anna.locator("details code").innerText()).replace(/\s/g, "");
check(newSecret !== a.secret, "neues Geheimnis");
await anna.getByLabel("Code aus der App (neuer Eintrag)").fill(totp(newSecret));
await anna.getByRole("button", { name: "Bestätigen" }).click();
await anna.locator("dialog ol code").first().waitFor();
const newCodes = await anna.locator("dialog ol code").allInnerTexts();
check(newCodes.length >= 8 && !newCodes.includes(a.codes[3]), "neue Wiederherstellungscodes im Dialog");
await anna.screenshot({ path: OUT + "/07-neue-codes.png" });
await anna.getByLabel("Ich habe die Codes gesichert.").check();
await anna.locator("dialog").getByRole("button", { name: "Weiter" }).click();

// Abmelden, alter Code gilt nicht mehr, neuer schon
await anna.getByRole("button", { name: "Abmelden" }).click();
await anna.getByLabel("Benutzername").fill("ANNA.M");
check((await anna.getByLabel("Benutzername").inputValue()) === "anna.m", "Login-Feld klein");
await anna.getByLabel("Passwort").fill("noch-ein-langes-pw");
await anna.getByLabel(/Code aus der App/).fill(a.codes[3]);
await anna.getByRole("button", { name: "Anmelden" }).click();
await anna.getByRole("alert").waitFor();
check(true, "alter Wiederherstellungscode gilt nicht mehr");
await anna.waitForTimeout(1500);
await anna.getByLabel("Passwort").fill("noch-ein-langes-pw");
await anna.getByLabel(/Code aus der App/).fill(newCodes[0]);
await anna.getByRole("button", { name: "Anmelden" }).click();
await anna.locator(".username", { hasText: "anna.m" }).waitFor({ timeout: 15000 });
check(true, "Anmeldung mit neuem Wiederherstellungscode");

// Konto löschen (Ben)
await ben.reload();
await ben.getByRole("button", { name: "Menü" }).click();
await ben.getByRole("button", { name: /^Konto: / }).click();
await ben.getByRole("button", { name: "Konto löschen" }).click();
check(!(await ben.locator("dialog .warning").count()), "keine Gruppenwarnung ohne Gruppen");
await ben.getByLabel("Aktuelles Passwort").fill(PW);
await ben.getByLabel("Code aus der App oder Wiederherstellungscode").fill(b.codes[0]);
await ben.getByRole("button", { name: "Konto endgültig löschen" }).click();
await ben.getByRole("button", { name: "Anmelden" }).waitFor();
check(true, "Konto gelöscht, zurück zur Anmeldung");

check(errors.length === 0, "keine Fehler in der Browser-Konsole " + JSON.stringify(errors));
await browser.close();
