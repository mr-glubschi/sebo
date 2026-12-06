// Tests für die Bibliotheks-Logik im Browser: `npm test` (Node führt TypeScript direkt aus).

import assert from "node:assert/strict";
import { test } from "node:test";

import type { Bookmark } from "./bindings/Bookmark.ts";
import type { Folder } from "./bindings/Folder.ts";
import type { GroupInfo } from "./bindings/GroupInfo.ts";
import { parseTarget } from "./dropTarget.ts";
import {
  bookmarkPlace,
  buildTree,
  countBookmarks,
  folderOptions,
  folderPlace,
  groupByFolder,
  parentPlace,
  parseRoute,
  PERSONAL,
  placeFromKey,
  placeKey,
  placeName,
  rootKey,
  routePath,
  samePlace,
  spacePlace,
  usernameInput,
  validUsername,
} from "./library.ts";
import { qrPath } from "./qr.ts";

function folder(id: number, name: string, parent: number | null, group: number | null = null): Folder {
  return {
    id,
    parent_id: parent,
    group_id: group,
    name,
    icon: null,
    color: null,
    position: 0,
    created_at: 0,
  };
}

function bookmark(id: number, folderId: number | null, group: number | null = null): Bookmark {
  return {
    id,
    folder_id: folderId,
    group_id: group,
    url: `https://${id}.example/`,
    title: String(id),
    image: null,
    icon: null,
    meta_status: "done",
    favorite: false,
    created_at: id,
    updated_at: id,
  };
}

function group(id: number, name: string, members = ["anna"]): GroupInfo {
  return { id, name, members, created_at: 0 };
}

// Eigene: Arbeit (1) > Projekte (2). Gruppe Familie (7): Ferien (3) > Italien (4).
// Gruppe Abc (8) ohne Ordner. Ordner 5 zeigt auf einen unbekannten Elternordner der Gruppe 7.
const folders = [
  folder(1, "Arbeit", null),
  folder(2, "Projekte", 1),
  folder(3, "Ferien", null, 7),
  folder(4, "Italien", 3, 7),
  folder(5, "Verwaist", 999, 7),
];
const groups = [group(7, "Familie", ["anna", "ben"]), group(8, "Abc")];
const tree = buildTree(folders, groups);

test("Routen für Gruppen", () => {
  assert.deepEqual(parseRoute("/g/7"), { kind: "group", id: 7 });
  assert.equal(routePath({ kind: "group", id: 7 }), "/g/7");
  assert.deepEqual(parseRoute("/f/3"), { kind: "folder", id: 3 });
  assert.deepEqual(parseRoute("/unsortiert"), { kind: "unsorted" });
  // Unsinn führt zur Startseite.
  for (const path of ["/g/", "/g/abc", "/g/-1", "/g/1/2", "/g/1234567890123456"]) {
    assert.deepEqual(parseRoute(path), { kind: "favorites" }, path);
  }
});

test("Baum trennt eigene Ordner und Gruppen", () => {
  assert.deepEqual(
    tree.children.get(null)?.map((f) => f.id),
    [1],
  );
  // Oberste Ebene der Gruppe (auch der Ordner mit unbekanntem Elternordner).
  assert.deepEqual(
    tree.children.get(rootKey(7))?.map((f) => f.id),
    [3, 5],
  );
  assert.deepEqual(
    tree.children.get(3)?.map((f) => f.id),
    [4],
  );
  // Gruppen nach Namen.
  assert.deepEqual(
    tree.groups.map((g) => g.name),
    ["Abc", "Familie"],
  );
  assert.equal(tree.groupById.get(7)?.name, "Familie");
  // Ohne Gruppen wie bisher.
  assert.equal(buildTree([folder(1, "A", null)]).groups.length, 0);
});

test("Orte", () => {
  assert.deepEqual(folderPlace(tree, 4), { folder_id: 4, group_id: 7 });
  assert.deepEqual(parentPlace(tree, folders[3]!), { folder_id: 3, group_id: 7 });
  // Unbekannter Elternordner = oberste Ebene des Bereichs.
  assert.deepEqual(parentPlace(tree, folders[4]!), { folder_id: null, group_id: 7 });
  assert.deepEqual(parentPlace(tree, folders[0]!), PERSONAL);
  assert.deepEqual(bookmarkPlace(bookmark(1, null, 7)), spacePlace(7));

  // Unsortiert des eigenen Bereichs ist nicht Unsortiert der Gruppe.
  assert.equal(samePlace(PERSONAL, spacePlace(7)), false);
  assert.equal(samePlace(spacePlace(7), spacePlace(7)), true);
  assert.equal(samePlace(folderPlace(tree, 3), spacePlace(7)), false);
  assert.equal(samePlace(folderPlace(tree, 3), { folder_id: 3, group_id: null }), true);

  for (const place of [PERSONAL, spacePlace(7), folderPlace(tree, 4), folderPlace(tree, 1)]) {
    assert.deepEqual(placeFromKey(tree, placeKey(place)), place);
  }
  assert.equal(placeKey(spacePlace(7)), "g:7");
  // Unsinn wird zum eigenen Unsortiert.
  assert.deepEqual(placeFromKey(tree, "g:x"), PERSONAL);
  assert.deepEqual(placeFromKey(tree, "abc"), PERSONAL);

  assert.equal(placeName(tree, PERSONAL, "Unsortiert"), "Unsortiert");
  assert.equal(placeName(tree, spacePlace(7), "Unsortiert"), "Familie: Unsortiert");
  assert.equal(placeName(tree, folderPlace(tree, 4), "Unsortiert"), "Italien");
});

test("Auswahlliste enthält eigene Ordner und Gruppen", () => {
  const options = folderOptions(tree, "Unsortiert");
  assert.deepEqual(
    options.map((o) => [o.key, o.name, o.depth]),
    [
      ["", "Unsortiert", 0],
      ["1", "Arbeit", 0],
      ["2", "Projekte", 1],
      ["g:8", "Abc: Unsortiert", 0],
      ["g:7", "Familie: Unsortiert", 0],
      ["3", "Ferien", 1],
      ["4", "Italien", 2],
      ["5", "Verwaist", 1],
    ],
  );
  // Ausgeschlossene Ordner samt Unterordnern fehlen.
  const keys = folderOptions(tree, "x", new Set([3, 4])).map((o) => o.key);
  assert.ok(!keys.includes("3") && !keys.includes("4"));
  assert.ok(keys.includes("g:7"));
});

test("Gruppierte Ansicht: eigene Ordner, eigenes Unsortiert, dann Gruppen", () => {
  const list = [
    bookmark(10, null, 7),
    bookmark(11, 4, 7),
    bookmark(12, null),
    bookmark(13, 2),
    bookmark(14, 3, 7),
    bookmark(15, 1),
    bookmark(16, null, 8),
  ];
  const { ordered, groups: sections } = groupByFolder(list, tree, null);
  assert.deepEqual(
    ordered.map((b) => b.id),
    [15, 13, 12, 16, 14, 11, 10],
  );
  assert.deepEqual(
    sections.map((s) => [s.folder?.id ?? null, s.group?.id ?? null, s.count]),
    [
      [1, null, 1],
      [2, null, 1],
      [null, null, 1],
      [null, 8, 1],
      [3, 7, 1],
      [4, 7, 1],
      [null, 7, 1],
    ],
  );
  // Zwei Unsortiert-Abschnitte verschiedener Bereiche werden nicht zusammengelegt.
  const both = groupByFolder([bookmark(1, null), bookmark(2, null, 7)], tree, null).groups;
  assert.equal(both.length, 2);

  // Innerhalb eines Gruppenordners beginnen die Pfade dort.
  const inside = groupByFolder([bookmark(1, 4, 7), bookmark(2, 3, 7)], tree, 3).groups;
  assert.deepEqual(
    inside.map((s) => s.path.map((f) => f.name)),
    [["Ferien"], ["Ferien", "Italien"]],
  );
});

test("Zähler je Ordner und Bereich", () => {
  const counts = countBookmarks([
    bookmark(1, null),
    bookmark(2, null),
    bookmark(3, null, 7),
    bookmark(4, 3, 7),
    bookmark(5, 3, 7),
  ]);
  assert.equal(counts.unsorted.get(null), 2);
  assert.equal(counts.unsorted.get(rootKey(7)), 1);
  assert.equal(counts.unsorted.get(rootKey(8)), undefined);
  assert.equal(counts.folders.get(3), 2);
});

test("Ablageziele", () => {
  assert.deepEqual(parseTarget("g:7"), { group: 7 });
  assert.equal(parseTarget("none"), "unsorted");
  assert.equal(parseTarget("root"), "root");
  assert.equal(parseTarget("fav"), "favorites");
  assert.equal(parseTarget("12"), 12);
  assert.deepEqual(parseTarget("before:3"), { place: "before", id: 3 });
  for (const value of ["g:", "g:-1", "g:abc", "-3", "0", "1.5", "", null, undefined]) {
    assert.equal(parseTarget(value), undefined, String(value));
  }
});

test("Benutzernamen werden beim Tippen klein", () => {
  assert.equal(usernameInput("Yannick"), "yannick");
  assert.equal(usernameInput(" Anna Maria "), "annamaria");
  assert.equal(validUsername("yannick"), true);
  assert.equal(validUsername("a.b_c-1"), true);
  for (const name of ["ab", "a".repeat(33), "Anna", "jürg", "аnna", "an na", "an/na"]) {
    assert.equal(validUsername(name), false, name);
  }
});

test("QR-Code als SVG-Pfad", () => {
  // 3×3: obere Zeile dunkel, Mitte nur rechts, unten links und rechts.
  const path = qrPath({ size: 3, modules: "111001101" });
  assert.equal(path, "M0 0h3v1h-3zM2 1h1v1h-1zM0 2h1v1h-1zM2 2h1v1h-1z");
  // Nur Zahlen und Pfadbefehle, nie fremder Text.
  assert.match(path, /^[Mhvz0-9 -]*$/);
  // Falsche Länge oder Grösse: leer statt kaputt.
  assert.equal(qrPath({ size: 3, modules: "1" }), "");
  assert.equal(qrPath({ size: 0, modules: "" }), "");
  assert.equal(qrPath({ size: -1, modules: "1" }), "");
});
