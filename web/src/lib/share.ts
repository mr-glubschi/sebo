// Android "Share" (Web Share Target): the app is opened with /share?url=…&text=…&title=….
// Some apps send the link in `text` or `title` instead of `url`.

import { findUrls } from "./links";

export interface Shared {
  /** Missing if the shared content contained no link. */
  url?: string;
  title?: string;
}

/** Reads a shared link from the address and cleans up the address. */
export function readShare(): Shared | null {
  if (location.pathname !== "/share") return null;
  const params = new URLSearchParams(location.search);
  history.replaceState(null, "", "/");

  const fields = ["url", "text", "title"].map((name) => params.get(name)?.trim() ?? "");
  const url = fields.map((field) => findUrls(field)[0]).find(Boolean);
  if (!url) return {};

  // Title: the title field, unless it contains a link itself.
  const title = fields[2] && findUrls(fields[2]).length === 0 ? fields[2].slice(0, 300) : undefined;
  return { url, title };
}
