// Tests for the app icons in `web/public/`: `npm test`.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const PUBLIC = new URL("../../public/", import.meta.url);
const read = (name: string) => readFileSync(new URL(name, PUBLIC));
const text = (name: string) => read(name).toString("utf8");

/** Width and height from the IHDR chunk of a PNG. */
function pngSize(name: string): [number, number] {
  const bytes = read(name);
  assert.deepEqual([...bytes.subarray(1, 4)], [0x50, 0x4e, 0x47], `${name} is a PNG`);
  return [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
}

test("every icon in the manifest exists with the declared size", () => {
  const manifest = JSON.parse(text("manifest.webmanifest")) as {
    icons: { src: string; sizes: string; purpose: string }[];
  };
  assert.ok(manifest.icons.some((icon) => icon.purpose === "maskable"));
  for (const icon of manifest.icons) {
    const [width, height] = pngSize(icon.src.replace(/^\//, ""));
    assert.equal(`${width}x${height}`, icon.sizes, icon.src);
  }
});

test("apple touch icon has the size iOS expects", () => {
  assert.deepEqual(pngSize("apple-touch-icon.png"), [180, 180]);
});

test("index.html, sidebar and Unraid template use the shipped icons", () => {
  const html = readFileSync(new URL("../../index.html", import.meta.url), "utf8");
  assert.match(html, /<link rel="icon" href="\/icon\.svg" type="image\/svg\+xml" \/>/);
  assert.match(html, /<link rel="apple-touch-icon" href="\/apple-touch-icon\.png" \/>/);
  const sidebar = readFileSync(new URL("./Sidebar.svelte", import.meta.url), "utf8");
  assert.match(sidebar, /<div class="brand"><img src="\/icon\.svg" alt=""[^>]*\/>SEBO<\/div>/);
  // Unraid loads the container icon from the public repository.
  const template = readFileSync(new URL("../../../unraid/sebo.xml", import.meta.url), "utf8");
  assert.match(template, /<Icon>https:\/\/raw\.githubusercontent\.com\/mr-glubschi\/sebo\/main\/web\/public\/icon-512\.png<\/Icon>/);
});

test("the SVG icon is self-contained (no scripts, no external references)", () => {
  const svg = text("icon.svg");
  assert.match(svg, /^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg"/);
  assert.doesNotMatch(svg, /<script|href=|<image|<foreignObject/i);
});
