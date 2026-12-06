import type { Bookmark } from "./bindings/Bookmark";
import type { Folder } from "./bindings/Folder";
import type { GroupInfo } from "./bindings/GroupInfo";
import type { ImportResult } from "./bindings/ImportResult";
import type { Library } from "./bindings/Library";
import type { Preview } from "./bindings/Preview";
import type { TotpSetup } from "./bindings/TotpSetup";
import type { UserInfo } from "./bindings/UserInfo";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly retryAfter?: number,
  ) {
    super(message);
  }
}

let unauthorizedHandler: (() => void) | undefined;

/** Called when the session has expired (401 outside the login). */
export function onUnauthorized(handler: () => void) {
  unauthorizedHandler = handler;
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const raw = body instanceof Blob;
  const response = await fetch(`/api${path}`, {
    method,
    headers:
      body === undefined ? {} : { "Content-Type": raw ? "text/html" : "application/json" },
    body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
  });

  if (!response.ok) await fail(response, path);
  if (response.status === 204) return undefined as T;
  return (await response.json()) as T;
}

async function fail(response: Response, path: string): Promise<never> {
  let message = `Error ${response.status}`;
  let retryAfter: number | undefined;
  try {
    const data = (await response.json()) as { error?: string; retry_after?: number };
    if (data.error) message = data.error;
    retryAfter = data.retry_after;
  } catch {
    // Response without JSON
  }
  if (response.status === 401 && !path.startsWith("/auth/")) unauthorizedHandler?.();
  throw new ApiError(message, response.status, retryAfter);
}

/**
 * Loads the library. With the ETag of the last state the server answers
 * with only 304 for unchanged data; then `null` is returned.
 */
async function loadLibrary(etag?: string): Promise<{ library: Library; etag?: string } | null> {
  const response = await fetch("/api/library", {
    headers: etag ? { "If-None-Match": etag } : {},
  });
  if (response.status === 304) return null;
  if (!response.ok) await fail(response, "/library");
  return {
    library: (await response.json()) as Library,
    etag: response.headers.get("ETag") ?? undefined,
  };
}

/** Error message for display. */
export function errorText(error: unknown): string {
  return error instanceof ApiError ? error.message : "Server not reachable";
}

export interface AuthStatus {
  authenticated: boolean;
  /** Can new users create an account themselves? */
  registration: boolean;
  username?: string;
}

/** Confirmation of sensitive account actions with password and code. */
export interface Confirmation {
  password: string;
  code: string;
}

export interface Registration extends TotpSetup {
  /** For the confirmation, expires after 15 minutes. */
  token: string;
}

/**
 * Place in the library: a folder, otherwise "Unsorted" of the group
 * (`group_id`) or the own "Unsorted" (both `null`).
 */
export interface Place {
  folder_id: number | null;
  group_id: number | null;
}

function parentFields(place: Place) {
  const { folder_id, group_id } = placeFields(place);
  return { parent_id: folder_id, group_id };
}

/** Only send `group_id` if no folder is given. */
function placeFields(place: Place): Place {
  return {
    folder_id: place.folder_id,
    group_id: place.folder_id === null ? place.group_id : null,
  };
}

export interface LoginResult {
  recovery_codes?: string[];
}

export interface NewBookmark {
  url: string;
  title?: string;
  place: Place;
}

export interface BookmarkChanges {
  url?: string;
  /** Empty = take the title from the page automatically again. */
  title?: string;
  place?: Place;
  favorite?: boolean;
}

export interface FolderChanges {
  name?: string;
  /** New parent folder; `folder_id: null` = top level of the space. */
  parent?: Place;
  /** `null` = default icon. */
  icon?: string | null;
  /** `null` = accent color. */
  color?: string | null;
}

export type BulkAction =
  | { action: "move"; place: Place }
  | { action: "delete" }
  | { action: "favorite" }
  | { action: "unfavorite" };

/** `move`: content into the parent folder, `delete`: delete it too. */
export type DeleteContents = "move" | "delete";

export const api = {
  status: () => request<AuthStatus>("GET", "/auth/status"),
  login: (username: string, password: string, code: string) =>
    request<LoginResult>("POST", "/auth/login", { username, password, code }),
  logout: () => request<void>("POST", "/auth/logout"),
  register: (username: string, password: string) =>
    request<Registration>("POST", "/auth/register", { username, password }),
  confirmRegistration: (token: string, code: string) =>
    request<{ recovery_codes: string[] }>("POST", "/auth/register/confirm", { token, code }),

  account: () => request<UserInfo>("GET", "/account"),
  changeUsername: (username: string, confirmation: Confirmation) =>
    request<UserInfo>("POST", "/account/username", { username, ...confirmation }),
  changePassword: (newPassword: string, confirmation: Confirmation) =>
    request<void>("POST", "/account/password", { new_password: newPassword, ...confirmation }),
  startTotp: (confirmation: Confirmation) =>
    request<TotpSetup>("POST", "/account/totp", confirmation),
  confirmTotp: (code: string) =>
    request<{ recovery_codes: string[] }>("POST", "/account/totp/confirm", { code }),
  deleteAccount: (confirmation: Confirmation) =>
    request<void>("POST", "/account/delete", confirmation),

  createGroup: (name: string) => request<GroupInfo>("POST", "/groups", { name }),
  renameGroup: (id: number, name: string) => request<GroupInfo>("PATCH", `/groups/${id}`, { name }),
  /** Always responds the same, whether the name exists or not. */
  invite: (id: number, username: string) =>
    request<void>("POST", `/groups/${id}/invite`, { username }),
  acceptInvite: (id: number) => request<GroupInfo>("POST", `/groups/${id}/accept`),
  declineInvite: (id: number) => request<void>("POST", `/groups/${id}/decline`),
  leaveGroup: (id: number) =>
    request<{ group_deleted: boolean }>("POST", `/groups/${id}/leave`),

  library: loadLibrary,

  createFolder: (name: string, parent: Place) =>
    request<Folder>("POST", "/folders", { name, ...parentFields(parent) }),
  updateFolder: (id: number, { parent, ...changes }: FolderChanges) =>
    request<Folder>(
      "PATCH",
      `/folders/${id}`,
      parent
        ? { ...changes, ...parentFields(parent) }
        : changes,
    ),
  deleteFolder: (id: number, contents: DeleteContents) =>
    request<void>("DELETE", `/folders/${id}?contents=${contents}`),
  deleteFolders: (ids: number[], contents: DeleteContents) =>
    request<void>("POST", "/folders/bulk-delete", { ids, contents }),
  /** Order of a level; folders from other levels are moved there. */
  orderFolders: (parent: Place, ids: number[]) =>
    request<void>("POST", "/folders/order", { ...parentFields(parent), ids }),
  mergeFolders: (target: number, sources: number[]) =>
    request<Folder>("POST", "/folders/merge", { target, sources }),

  createBookmark: ({ place, ...bookmark }: NewBookmark) =>
    request<Bookmark>("POST", "/bookmarks", { ...bookmark, ...placeFields(place) }),
  updateBookmark: (id: number, { place, ...changes }: BookmarkChanges) =>
    request<Bookmark>(
      "PATCH",
      `/bookmarks/${id}`,
      place ? { ...changes, ...placeFields(place) } : changes,
    ),
  deleteBookmark: (id: number) => request<void>("DELETE", `/bookmarks/${id}`),
  bulkBookmarks: (ids: number[], action: BulkAction) =>
    request<{ changed: number }>(
      "POST",
      "/bookmarks/bulk",
      action.action === "move"
        ? { ids, action: "move", ...placeFields(action.place) }
        : { ids, ...action },
    ),
  refreshBookmark: (id: number) => request<Bookmark>("POST", `/bookmarks/${id}/refresh`),
  removeImage: (id: number) => request<Bookmark>("DELETE", `/bookmarks/${id}/image`),
  preview: (url: string) => request<Preview>("POST", "/preview", { url }),
  importFile: (file: File) => request<ImportResult>("POST", "/import", file),
};
