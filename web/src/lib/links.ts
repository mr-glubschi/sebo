// Find links in free text (dropping text, sharing, pasting).

const URL_PATTERN = /https?:\/\/[^\s<>"'`]+/g;
const TRAILING = /[.,;:!?)\]}'"»«“”‘’]$/;

function count(text: string, char: string): number {
  return text.split(char).length - 1;
}

/**
 * All http(s) addresses in the text. Punctuation at the end ("See https://a.de/.")
 * belongs to the sentence, not the address. Closing brackets stay if the
 * address itself contains an opening one (e.g. Wikipedia articles).
 */
export function findUrls(text: string): string[] {
  const result: string[] = [];
  for (const match of text.matchAll(URL_PATTERN)) {
    let url = match[0];
    while (TRAILING.test(url)) {
      const last = url.charAt(url.length - 1);
      if (last === ")" && count(url, "(") >= count(url, ")")) break;
      if (last === "]" && count(url, "[") >= count(url, "]")) break;
      url = url.slice(0, -1);
    }
    result.push(url);
  }
  return result;
}

/** Only http(s); returns the normalized form. */
export function normalizeUrl(raw: string): string | null {
  try {
    const url = new URL(raw.trim());
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}
