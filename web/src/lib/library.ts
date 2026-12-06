// Hilfsfunktionen für Ordnerbaum, Routen, Sortierung und Einstellungen.

import type { Place } from "./api";
import type { Bookmark } from "./bindings/Bookmark";
import type { Folder } from "./bindings/Folder";
import type { GroupInfo } from "./bindings/GroupInfo";

/** `unsorted` = eigenes Unsortiert, `group` = Unsortiert einer Gruppe. */
export type Route =
  | { kind: "favorites" }
  | { kind: "all" }
  | { kind: "unsorted" }
  | { kind: "group"; id: number }
  | { kind: "folder"; id: number };

/** Unbekannte Adressen führen zur Startseite (Favoriten). */
export function parseRoute(path: string): Route {
  if (path === "/alle") return { kind: "all" };
  if (path === "/unsortiert") return { kind: "unsorted" };
  const match = /^\/(f|g)\/(\d{1,15})$/.exec(path);
  if (match) return { kind: match[1] === "g" ? "group" : "folder", id: Number(match[2]) };
  return { kind: "favorites" };
}

export function routePath(route: Route): string {
  switch (route.kind) {
    case "favorites":
      return "/";
    case "all":
      return "/alle";
    case "unsorted":
      return "/unsortiert";
    case "group":
      return `/g/${route.id}`;
    case "folder":
      return `/f/${route.id}`;
  }
}

export function sameRoute(a: Route, b: Route): boolean {
  return routePath(a) === routePath(b);
}

export interface Tree {
  byId: Map<number, Folder>;
  /**
   * Unterordner je Ordner. Oberste Ebene: `null` für die eigenen Ordner,
   * `rootKey(gruppe)` (negativ) für die einer Gruppe. Eigene Reihenfolge, sonst nach Namen.
   */
  children: Map<number | null, Folder[]>;
  /** Gruppen des Benutzers, nach Namen sortiert. */
  groups: GroupInfo[];
  groupById: Map<number, GroupInfo>;
}

const collator = new Intl.Collator("de", { sensitivity: "base", numeric: true });

/** Schlüssel der obersten Ebene eines Bereichs in `Tree.children`. */
export function rootKey(groupId: number | null): number | null {
  return groupId === null ? null : -groupId;
}

export function buildTree(folders: Folder[], groups: GroupInfo[] = []): Tree {
  const byId = new Map(folders.map((folder) => [folder.id, folder]));
  const children = new Map<number | null, Folder[]>();
  for (const folder of folders) {
    // Unbekannter Elternordner: oben einsortieren statt verschwinden lassen.
    const parent =
      folder.parent_id !== null && byId.has(folder.parent_id)
        ? folder.parent_id
        : rootKey(folder.group_id);
    const list = children.get(parent) ?? [];
    list.push(folder);
    children.set(parent, list);
  }
  for (const list of children.values())
    list.sort((a, b) => a.position - b.position || collator.compare(a.name, b.name) || a.id - b.id);
  const sortedGroups = [...groups].sort(
    (a, b) => collator.compare(a.name, b.name) || a.id - b.id,
  );
  return {
    byId,
    children,
    groups: sortedGroups,
    groupById: new Map(sortedGroups.map((group) => [group.id, group])),
  };
}

// ---- Orte: Ordner oder „Unsortiert“ bzw. oberste Ebene eines Bereichs ----

export const PERSONAL: Place = { folder_id: null, group_id: null };

export function bookmarkPlace(bookmark: Bookmark): Place {
  return { folder_id: bookmark.folder_id, group_id: bookmark.group_id };
}

/** Übergeordneter Ort eines Ordners (wie in `buildTree`: unbekannter Elternordner = oben). */
export function parentPlace(tree: Tree, folder: Folder): Place {
  const parent = folder.parent_id !== null && tree.byId.has(folder.parent_id);
  return { folder_id: parent ? folder.parent_id : null, group_id: folder.group_id };
}

export function folderPlace(tree: Tree, id: number): Place {
  return { folder_id: id, group_id: tree.byId.get(id)?.group_id ?? null };
}

/** Ort ohne Ordner in einer Gruppe bzw. im eigenen Bereich. */
export function spacePlace(groupId: number | null): Place {
  return { folder_id: null, group_id: groupId };
}

export function samePlace(a: Place, b: Place): boolean {
  return a.folder_id !== null || b.folder_id !== null
    ? a.folder_id === b.folder_id
    : a.group_id === b.group_id;
}

/** Text-Schlüssel, z. B. für `<select>`: Ordner-ID, `g:<gruppe>` oder leer. */
export function placeKey(place: Place): string {
  if (place.folder_id !== null) return String(place.folder_id);
  return place.group_id === null ? "" : `g:${place.group_id}`;
}

export function placeFromKey(tree: Tree, key: string): Place {
  const group = /^g:(\d+)$/.exec(key);
  if (group) return spacePlace(Number(group[1]));
  const id = Number(key);
  return key !== "" && Number.isInteger(id) ? folderPlace(tree, id) : PERSONAL;
}

/**
 * Anzeigename eines Orts. `none`: Bezeichnung für den Ort ohne Ordner, etwa
 * „Unsortiert“ (Bookmarks) oder „oberste Ebene“ (Ordner).
 */
export function placeName(tree: Tree, place: Place, none: string): string {
  if (place.folder_id !== null) return tree.byId.get(place.folder_id)?.name ?? "?";
  if (place.group_id === null) return none;
  return `${tree.groupById.get(place.group_id)?.name ?? "Gruppe"}: ${none}`;
}

/** Der Ordner und alle seine Unterordner. */
export function subtree(tree: Tree, id: number): Set<number> {
  const result = new Set<number>();
  const stack = [id];
  while (stack.length > 0) {
    const current = stack.pop()!;
    if (result.has(current)) continue;
    result.add(current);
    for (const child of tree.children.get(current) ?? []) stack.push(child.id);
  }
  return result;
}

/** Pfad von der obersten Ebene bis zum Ordner. */
export function folderPath(tree: Tree, id: number): Folder[] {
  const path: Folder[] = [];
  let current = tree.byId.get(id);
  while (current && path.length < 100) {
    path.unshift(current);
    current = current.parent_id === null ? undefined : tree.byId.get(current.parent_id);
  }
  return path;
}

export interface FolderOption {
  /** Wie `placeKey`. */
  key: string;
  name: string;
  depth: number;
}

/**
 * Alle Orte in Baumreihenfolge für eine Auswahlliste: der eigene Ort ohne
 * Ordner (`none`), die eigenen Ordner, dann je Gruppe ihr Ort ohne Ordner
 * und ihre Ordner.
 */
export function folderOptions(
  tree: Tree,
  none: string,
  exclude: Set<number> = new Set(),
): FolderOption[] {
  const result: FolderOption[] = [];
  const walk = (parent: number | null, depth: number) => {
    for (const folder of tree.children.get(parent) ?? []) {
      if (exclude.has(folder.id)) continue;
      result.push({ key: String(folder.id), name: folder.name, depth });
      walk(folder.id, depth + 1);
    }
  };
  result.push({ key: "", name: none, depth: 0 });
  walk(null, 0);
  for (const group of tree.groups) {
    result.push({ key: `g:${group.id}`, name: `${group.name}: ${none}`, depth: 0 });
    walk(rootKey(group.id), 1);
  }
  return result;
}

/** Abschnitt der gruppierten Ansicht: `count` Bookmarks ab `start`. */
export interface BookmarkGroup {
  /** `null` = Unsortiert (des Bereichs `group`). */
  folder: Folder | null;
  /** Gruppe, zu der der Abschnitt gehört; `null` = eigener Bereich. */
  group: GroupInfo | null;
  /** Pfad ab dem Ausgangsordner (bzw. der obersten Ebene) bis zum Ordner. */
  path: Folder[];
  start: number;
  count: number;
}

/**
 * Ordnet Bookmarks nach Ordnern in Baumreihenfolge (jeder Ordner, dann seine
 * Unterordner): erst die eigenen Ordner und das eigene Unsortiert, dann je
 * Gruppe ihre Ordner und ihr Unsortiert. Innerhalb eines Ordners bleibt die
 * bisherige Reihenfolge (Sortierung oder Suchrang). `root`: Ausgangsordner,
 * die Pfade beginnen dort.
 */
export function groupByFolder(
  bookmarks: Bookmark[],
  tree: Tree,
  root: number | null,
): { ordered: Bookmark[]; groups: BookmarkGroup[] } {
  const rank = new Map<number, number>();
  /** Rang von „Unsortiert“ je Bereich (Schlüssel wie `rootKey`). */
  const unsortedRank = new Map<number | null, number>();
  let next = 0;
  const walk = (parent: number) => {
    rank.set(parent, next++);
    for (const child of tree.children.get(parent) ?? []) if (!rank.has(child.id)) walk(child.id);
  };
  if (root !== null) walk(root);
  for (const space of [null, ...tree.groups.map((group) => group.id)]) {
    const key = rootKey(space);
    for (const folder of tree.children.get(key) ?? []) if (!rank.has(folder.id)) walk(folder.id);
    unsortedRank.set(key, next++);
  }
  // Unbekannte Ordner und Gruppen ans Ende.
  const last = next;
  const key = (b: Bookmark) =>
    b.folder_id === null
      ? (unsortedRank.get(rootKey(b.group_id)) ?? last)
      : (rank.get(b.folder_id) ?? last);
  const ordered = bookmarks
    .map((bookmark, index) => ({ bookmark, index, rank: key(bookmark) }))
    .sort((a, b) => a.rank - b.rank || a.index - b.index)
    .map((entry) => entry.bookmark);

  const groups: BookmarkGroup[] = [];
  ordered.forEach((bookmark, index) => {
    const folder = bookmark.folder_id === null ? undefined : tree.byId.get(bookmark.folder_id);
    const group = bookmark.group_id === null ? null : (tree.groupById.get(bookmark.group_id) ?? null);
    const previous = groups.at(-1);
    if (
      previous &&
      (previous.folder?.id ?? null) === (folder?.id ?? null) &&
      previous.group?.id === group?.id
    ) {
      previous.count++;
      return;
    }
    let path = folder ? folderPath(tree, folder.id) : [];
    const from = root === null ? -1 : path.findIndex((f) => f.id === root);
    if (from > 0) path = path.slice(from);
    groups.push({ folder: folder ?? null, group, path, start: index, count: 1 });
  });
  return { ordered, groups };
}

/** Zählt die Bookmarks je Ordner und je „Unsortiert“ (Schlüssel wie `rootKey`). */
export function countBookmarks(bookmarks: Bookmark[]): {
  folders: Map<number, number>;
  unsorted: Map<number | null, number>;
} {
  const folders = new Map<number, number>();
  const unsorted = new Map<number | null, number>();
  for (const b of bookmarks) {
    if (b.folder_id !== null) folders.set(b.folder_id, (folders.get(b.folder_id) ?? 0) + 1);
    else {
      const key = rootKey(b.group_id);
      unsorted.set(key, (unsorted.get(key) ?? 0) + 1);
    }
  }
  return { folders, unsorted };
}

/** Normalisiert die Eingabe eines Benutzernamens beim Tippen (wie der Server: klein). */
export function usernameInput(value: string): string {
  return value.toLowerCase().replace(/\s/g, "");
}

/** Gültiger Benutzername wie im Server: 3–32 Zeichen aus `a-z 0-9 . _ -`. */
export function validUsername(value: string): boolean {
  return /^[a-z0-9._-]{3,32}$/.test(value);
}

export type ViewMode = "cards" | "list" | "compact";
export type SortMode = "new" | "old" | "name";

export const VIEW_MODES: ViewMode[] = ["cards", "list", "compact"];
export const SORT_MODES: SortMode[] = ["new", "old", "name"];

export function sortBookmarks(bookmarks: Bookmark[], mode: SortMode): Bookmark[] {
  const sorted = [...bookmarks];
  switch (mode) {
    case "new":
      return sorted.sort((a, b) => b.created_at - a.created_at || b.id - a.id);
    case "old":
      return sorted.sort((a, b) => a.created_at - b.created_at || a.id - b.id);
    case "name":
      return sorted.sort((a, b) => collator.compare(a.title, b.title) || a.id - b.id);
  }
}

export function host(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
}

/** Gleichbleibende Zahl (0–359) pro Text, wählt die Farbe des Buchstaben-Platzhalters. */
export function hue(text: string): number {
  let hash = 0;
  for (const char of text) hash = (hash * 31 + char.codePointAt(0)!) % 360;
  return hash;
}

/** Gespeicherte Einstellung lesen. Ohne Speicher (privates Fenster) gilt der Standard. */
export function loadPref<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const value = localStorage.getItem(`sebo.${key}`);
    return allowed.find((option) => option === value) ?? fallback;
  } catch {
    return fallback;
  }
}

export function savePref(key: string, value: string) {
  try {
    localStorage.setItem(`sebo.${key}`, value);
  } catch {
    // ohne Speicher eben nicht
  }
}
