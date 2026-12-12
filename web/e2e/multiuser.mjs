// End-to-end test for multiple users and groups. Run via `./run.sh`
// (or `npm run e2e`), screenshots go to the folder from the first argument.

import { createHmac } from "node:crypto";
import { createRequire } from "node:module";
const require = createRequire(process.env.NODE_PATH + "/");
const { chromium } = require("playwright");

const BASE = "http://127.0.0.1:8099";
const OUT = process.argv[2];
const PW = "a-long-passphrase";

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
  if (!cond) throw new Error("FAILED: " + msg);
  console.log("ok  " + msg);
};

async function register(page, typed, expected) {
  await page.goto(BASE + "/");
  await page.getByRole("button", { name: "Create account" }).click();
  const name = page.getByLabel("Username");
  await name.pressSequentially(typed);
  check((await name.inputValue()) === expected, `username lowercased while typing: ${typed} → ${expected}`);
  await page.getByLabel(/^Password \(at least/).fill(PW);
  await page.getByLabel("Repeat password").fill(PW);
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("img", { name: "QR code for the authenticator app" }).waitFor();
  const path = await page.locator("svg[aria-label='QR code for the authenticator app'] path").getAttribute("d");
  check(path && path.length > 100, "QR code drawn as SVG");
  await page.getByText("Can't scan the QR code?").click();
  const secret = (await page.locator("details code").innerText()).replace(/\s/g, "");
  check(/^[A-Z2-7]{16,}$/.test(secret), "secret shown for manual entry");
  // Wrong code first.
  await page.getByLabel("Code from the app").fill("000000");
  await page.getByRole("button", { name: "Create account" }).click();
  await page.getByRole("alert").waitFor();
  check(true, "wrong code rejected: " + (await page.getByRole("alert").innerText()));
  await page.getByLabel("Code from the app").fill(totp(secret));
  await page.getByRole("button", { name: "Create account" }).click();
  await page.getByRole("heading", { name: "Recovery codes" }).waitFor();
  const codes = await page.locator("ol code").allInnerTexts();
  check(codes.length >= 8, `${codes.length} recovery codes`);
  await page.getByLabel("I have saved the codes.").check();
  await page.getByRole("button", { name: "Continue" }).click();
  await page.locator(".username", { hasText: expected }).waitFor({ state: "attached" });
  check(true, `signed in as ${expected}`);
  return { secret, codes };
}

const browser = await chromium.launch();
const anna = await (await browser.newContext({ viewport: { width: 1280, height: 860 } })).newPage();
const ben = await (await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })).newPage();
const errors = [];
for (const p of [anna, ben]) {
  p.on("pageerror", (e) => errors.push(e.message));
  // Deliberately wrong input (401/409) is expected, nothing else.
  p.on("console", (m) => m.type() === "error" && !/status of (401|409)/.test(m.text()) && errors.push(m.text()));
}

// Sign-in page with registration button
await anna.goto(BASE + "/");
await anna.screenshot({ path: OUT + "/01-login.png" });
const a = await register(anna, "Anna", "anna");
await anna.screenshot({ path: OUT + "/02-home.png" });

// Sidebar shows the app icon in front of the name
const brand = anna.locator("nav .brand");
check((await brand.innerText()).trim() === "SEBO", "sidebar brand text");
check(await brand.locator("img").evaluate((img) => img.complete && img.naturalWidth > 0), "sidebar icon loaded");
for (const path of ["/icon.svg", "/icon-192.png", "/icon-512.png", "/icon-maskable-512.png", "/apple-touch-icon.png"]) {
  const response = await anna.request.get(BASE + path);
  check(response.ok(), `${path} served`);
}

// A duplicate name is rejected
const ctx3 = await browser.newContext();
const eve = await ctx3.newPage();
await eve.goto(BASE + "/");
await eve.getByRole("button", { name: "Create account" }).click();
await eve.getByLabel("Username").fill("anna");
await eve.getByLabel(/^Password \(at least/).fill(PW);
await eve.getByLabel("Repeat password").fill(PW);
await eve.getByRole("button", { name: "Continue" }).click();
await eve.getByRole("alert").waitFor();
check(/taken/i.test(await eve.getByRole("alert").innerText()), "taken name rejected: " + (await eve.getByRole("alert").innerText()));

// Create a group
await anna.getByRole("button", { name: "New group" }).click();
await anna.getByLabel("Name").fill("Family");
await anna.getByRole("button", { name: "Create" }).click();
await anna.waitForURL(/\/g\/\d+$/);
const groupId = Number(anna.url().split("/").pop());
check(true, `group created, view ${anna.url()}`);

// Bookmark in the group (the group's unsorted is preselected)
await anna.getByRole("button", { name: "Add", exact: true }).click();
await anna.getByLabel("Address").fill("https://holidays.example/");
await anna.getByLabel("Title").fill("Holiday home");
const selected = await anna.locator("dialog select").evaluate((s) => s.options[s.selectedIndex].text.trim());
check(selected === "Family: Unsorted", "preselection in the dialog: " + selected);
await anna.locator("dialog button[type=submit]").click();
await anna.getByText("Holiday home").first().waitFor();
check(true, "bookmark saved in the group");

// Personal folder + personal bookmark
await anna.getByRole("button", { name: "New folder", exact: true }).click();
await anna.getByLabel("Name").fill("Private");
await anna.locator("dialog button[type=submit]").click();
await anna.locator("aside").getByText("Private").waitFor();

// Register Ben (phone)
const b = await register(ben, "BEN", "ben");
await ben.screenshot({ path: OUT + "/03-ben-mobile.png" });

// Invitation: unknown name and Ben, same feedback
async function invite(name) {
  await anna.getByRole("button", { name: "Actions for group Family" }).first().click();
  await anna.getByRole("menuitem", { name: "Invite …" }).click();
  await anna.getByLabel("Username").fill(name);
  await anna.getByRole("button", { name: "Invite", exact: true }).click();
  const toast = anna.getByText(`Invitation sent to “${name}”`).last();
  await toast.waitFor();
  return (await toast.innerText()).replace(name, "<name>");
}
const t1 = await invite("nobody");
await anna.waitForTimeout(300);
const t2 = await invite("ben");
check(t1 === t2, `same feedback for unknown and known name: “${t1}”`);

// Ben sees the invitation in the menu (phone) and accepts
await ben.reload();
await ben.getByRole("button", { name: "Menu" }).click();
await ben.getByText("invites you to").waitFor();
check((await ben.getByText("invites you to").innerText()).includes("anna"), "invitation shows the inviter");
await ben.waitForTimeout(600); await ben.screenshot({ path: OUT + "/04-ben-invitation.png" });
await ben.getByRole("button", { name: "Accept" }).click();
await ben.getByRole("button", { name: "Actions for group Family" }).waitFor();
await ben.locator("#sidebar a[href=\"/all\"]").click();
await ben.getByText("Holiday home").first().waitFor();
check(true, "Ben sees the group bookmark under All");
check(!(await ben.getByText("Private").count()), "Ben does not see Anna's personal folder");

// Anna: drag the bookmark from the group into her own folder (desktop drag)
await anna.goto(BASE + "/g/" + groupId);
const card = anna.getByText("Holiday home").first();
await card.waitFor();
const target = anna.locator("aside [data-drop]").filter({ hasText: "Private" }).first();
const cb = await card.boundingBox();
const tb = await target.boundingBox();
await anna.mouse.move(cb.x + cb.width / 2, cb.y + cb.height / 2);
await anna.mouse.down();
await anna.mouse.move(cb.x + 30, cb.y + 30, { steps: 5 });
await anna.mouse.move(tb.x + tb.width / 2, tb.y + tb.height / 2, { steps: 10 });
await anna.mouse.up();
await anna.waitForTimeout(800);
const lib = await anna.evaluate(() => fetch("/api/library").then((r) => r.json()));
const moved = lib.bookmarks.find((x) => x.title === "Holiday home");
check(moved.group_id === null && moved.folder_id !== null, "moved from the group into the personal folder by dragging");
// and back via the move dialog
await anna.goto(BASE + "/all");
await anna.getByText("Holiday home").first().click({ button: "right" });
await anna.getByRole("menuitem", { name: "Move to …" }).click();
await anna.locator("dialog select").selectOption({ label: "Family: Unsorted" });
await anna.locator("dialog button[type=submit]").click();
await anna.waitForTimeout(500);
const lib2 = await anna.evaluate(() => fetch("/api/library").then((r) => r.json()));
check(lib2.bookmarks.find((x) => x.title === "Holiday home").group_id === groupId, "moved back into the group via the dialog");

await ben.reload();
await ben.getByRole("button", { name: "Menu" }).click();
await ben.waitForTimeout(600);
await ben.screenshot({ path: OUT + "/04b-ben-group.png" });
// Ben leaves: normal message
await ben.reload();
await ben.getByRole("button", { name: "Menu" }).click();
await ben.getByRole("button", { name: "Actions for group Family" }).first().click();
await ben.getByRole("menuitem", { name: "Leave group" }).click();
const benMsg = await ben.locator("dialog p").first().innerText();
check(!benMsg.includes("last member"), "leaving with other members: " + benMsg.slice(0, 60) + "…");
await ben.waitForTimeout(300); await ben.screenshot({ path: OUT + "/05-ben-leave.png" });
await ben.getByRole("button", { name: "Leave", exact: true }).click();
await ben.waitForTimeout(500);
check(!(await ben.getByText("Holiday home").count()), "Ben sees nothing after leaving");

// Deleting Anna's account names the group in which she is the last member
await anna.reload();
await anna.getByRole("button", { name: /^Account: / }).click();
await anna.getByRole("button", { name: "Delete account" }).click();
const warn = await anna.locator("dialog .warning").innerText();
check(warn.includes("Family"), "delete-account dialog names the group deleted with it");
await anna.screenshot({ path: OUT + "/06-delete-account.png" });
await anna.getByRole("button", { name: "Back" }).click();

// Change the username (with a recovery code)
await anna.getByRole("button", { name: "Change username" }).click();
const nameInput = anna.getByLabel("New username");
await nameInput.fill("");
await nameInput.pressSequentially("Anna.M");
check((await nameInput.inputValue()) === "anna.m", "new name lowercased while typing");
await anna.getByLabel("Current password").fill(PW);
await anna.getByLabel("Code from the app or recovery code").fill(a.codes[0]);
await anna.getByRole("button", { name: "Change" }).click();
await anna.locator(".username", { hasText: "anna.m" }).waitFor();
check(true, "username changed");

// Anna leaves as the last one: warning
await anna.getByRole("button", { name: "Actions for group Family" }).first().click();
await anna.getByRole("menuitem", { name: "Leave group" }).click();
const lastMsg = await anna.locator("dialog p").first().innerText();
check(lastMsg === "You are the last member. The group and all its folders and links will be permanently deleted.", "warning for the last member");
await anna.getByRole("button", { name: "Leave and delete" }).click();
await anna.waitForTimeout(500);
const lib3 = await anna.evaluate(() => fetch("/api/library").then((r) => r.json()));
check(lib3.groups.length === 0 && !lib3.bookmarks.some((x) => x.title === "Holiday home"), "group deleted including its links");

// Change the password
await anna.getByRole("button", { name: /^Account: / }).click();
await anna.getByRole("button", { name: "Change password" }).click();
await anna.getByLabel(/^New password \(at least/).fill("another-long-passphrase");
await anna.getByLabel("Repeat new password").fill("another-long-passphrase");
await anna.getByLabel("Current password").fill(PW);
await anna.getByLabel("Code from the app or recovery code").fill(a.codes[1]);
await anna.getByRole("button", { name: "Change password" }).click();
await anna.getByText("Password changed. Other devices have been signed out.").waitFor();
check(true, "password changed");

// Set up two-factor again
await anna.getByRole("button", { name: /^Account: / }).click();
await anna.getByRole("button", { name: "Set up two-factor again" }).click();
await anna.getByLabel("Current password").fill("another-long-passphrase");
await anna.getByLabel("Code from the app or recovery code").fill(a.codes[2]);
await anna.getByRole("button", { name: "Continue" }).click();
await anna.getByText("Can't scan the QR code?").click();
const newSecret = (await anna.locator("details code").innerText()).replace(/\s/g, "");
check(newSecret !== a.secret, "new secret");
await anna.getByLabel("Code from the app (new entry)").fill(totp(newSecret));
await anna.getByRole("button", { name: "Confirm" }).click();
await anna.locator("dialog ol code").first().waitFor();
const newCodes = await anna.locator("dialog ol code").allInnerTexts();
check(newCodes.length >= 8 && !newCodes.includes(a.codes[3]), "new recovery codes in the dialog");
await anna.screenshot({ path: OUT + "/07-new-codes.png" });
await anna.getByLabel("I have saved the codes.").check();
await anna.locator("dialog").getByRole("button", { name: "Continue" }).click();

// Sign out, the old code no longer works, the new one does
await anna.getByRole("button", { name: "Sign out" }).click();
await anna.getByLabel("Username").fill("ANNA.M");
check((await anna.getByLabel("Username").inputValue()) === "anna.m", "sign-in field lowercased");
await anna.getByLabel("Password").fill("another-long-passphrase");
await anna.getByLabel(/Code from the app/).fill(a.codes[3]);
await anna.getByRole("button", { name: "Sign in" }).click();
await anna.getByRole("alert").waitFor();
check(true, "old recovery code no longer works");
await anna.waitForTimeout(1500);
await anna.getByLabel("Password").fill("another-long-passphrase");
await anna.getByLabel(/Code from the app/).fill(newCodes[0]);
await anna.getByRole("button", { name: "Sign in" }).click();
await anna.locator(".username", { hasText: "anna.m" }).waitFor({ timeout: 15000 });
check(true, "sign-in with a new recovery code");

// Delete the account (Ben)
await ben.reload();
await ben.getByRole("button", { name: "Menu" }).click();
await ben.getByRole("button", { name: /^Account: / }).click();
await ben.getByRole("button", { name: "Delete account" }).click();
check(!(await ben.locator("dialog .warning").count()), "no group warning without groups");
await ben.getByLabel("Current password").fill(PW);
await ben.getByLabel("Code from the app or recovery code").fill(b.codes[0]);
await ben.getByRole("button", { name: "Delete account permanently" }).click();
await ben.getByRole("button", { name: "Sign in" }).waitFor();
check(true, "account deleted, back to sign-in");

check(errors.length === 0, "no errors in the browser console " + JSON.stringify(errors));
await browser.close();
