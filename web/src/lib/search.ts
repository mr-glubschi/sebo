// Fuzzy search over title and domain (uFuzzy), entirely in the browser.

import uFuzzy from "@leeoniya/ufuzzy";
import type { Bookmark } from "./bindings/Bookmark";
import { host } from "./library";

/** Title split into parts, `match` = hit (for highlighting, text only). */
export type Part = { text: string; match: boolean };

export interface Hit {
  bookmark: Bookmark;
  title: Part[];
}

const MAX_RESULTS = 200;

// Unicode settings per the uFuzzy docs so umlauts and other scripts count as word parts.
const fuzzy = new uFuzzy({
  intraMode: 1,
  intraIns: 1,
  unicode: true,
  interSplit: String.raw`[^\p{L}\d']+`,
  intraSplit: String.raw`\p{Ll}\p{Lu}`,
  intraBound: String.raw`\p{Ll}\p{Lu}`,
  intraChars: String.raw`[\p{L}\d']`,
  intraContr: String.raw`'\p{L}{1,2}\b`,
});

/** "Ärger" also finds "arger" and vice versa (same length, so hit ranges still match). */
function fold(text: string): string {
  return uFuzzy.latinize(text);
}

export class SearchIndex {
  private readonly haystack: string[];

  constructor(private readonly bookmarks: Bookmark[]) {
    // Title and domain separated by a line break so hits are not
    // assembled across the boundary.
    this.haystack = bookmarks.map((b) => fold(`${b.title}\n${host(b.url)}`));
  }

  /** At most `MAX_RESULTS` hits, plus the total count. */
  search(query: string): { hits: Hit[]; total: number } {
    const needle = fold(query.trim());
    if (needle === "") return { hits: [], total: 0 };
    // outOfOrder: search words in any order.
    const [indexes, info, order] = fuzzy.search(this.haystack, needle, 1, 1000);
    if (!indexes) return { hits: [], total: 0 };

    const hits: Hit[] = [];
    if (info && order) {
      for (const position of order.slice(0, MAX_RESULTS)) {
        const index = info.idx[position];
        const bookmark = index === undefined ? undefined : this.bookmarks[index];
        if (!bookmark) continue;
        hits.push({ bookmark, title: highlight(bookmark.title, info.ranges[position] ?? []) });
      }
    } else {
      // Without ranking (search words in a different order or very many
      // hits): in the original order.
      for (const index of indexes.slice(0, MAX_RESULTS)) {
        const bookmark = this.bookmarks[index];
        if (bookmark) hits.push({ bookmark, title: highlightTerms(bookmark.title, needle) });
      }
    }
    return { hits, total: indexes.length };
  }
}

/**
 * Highlighting without uFuzzy hit ranges (search words in a different
 * order): mark every search word as a substring in the title.
 */
function highlightTerms(title: string, needle: string): Part[] {
  const folded = fold(title).toLowerCase();
  const marked = new Array<boolean>(title.length).fill(false);
  for (const term of needle.toLowerCase().split(/\s+/).filter(Boolean)) {
    let from = 0;
    for (;;) {
      const at = folded.indexOf(term, from);
      if (at < 0) break;
      marked.fill(true, at, at + term.length);
      from = at + term.length;
    }
  }
  const parts: Part[] = [];
  for (let i = 0; i < title.length; i++) {
    const last = parts[parts.length - 1];
    if (last && last.match === marked[i]) last.text += title[i];
    else parts.push({ text: title[i] ?? "", match: marked[i] ?? false });
  }
  return parts.length > 0 ? parts : plain(title);
}

function plain(text: string): Part[] {
  return [{ text, match: false }];
}

/** Splits the title by the hit ranges (pairs of start and end). */
function highlight(title: string, ranges: number[]): Part[] {
  const parts: Part[] = [];
  let position = 0;
  for (let i = 0; i + 1 < ranges.length; i += 2) {
    const start = ranges[i] ?? 0;
    const end = Math.min(ranges[i + 1] ?? 0, title.length);
    if (start >= title.length) break;
    if (start > position) parts.push({ text: title.slice(position, start), match: false });
    if (end > start) parts.push({ text: title.slice(start, end), match: true });
    position = Math.max(position, end);
  }
  if (position < title.length) parts.push({ text: title.slice(position), match: false });
  return parts;
}
