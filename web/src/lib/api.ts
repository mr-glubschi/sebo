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

/** Wird aufgerufen, wenn die Sitzung abgelaufen ist (401 außerhalb des Logins). */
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
  let message = `Fehler ${response.status}`;
  let retryAfter: number | undefined;
  try {
    const data = (await response.json()) as { error?: string; retry_after?: number };
    if (data.error) message = data.error;
    retryAfter = data.retry_after;
  } catch {
    // Antwort ohne JSON
  }
  if (response.status === 401 && !path.startsWith("/auth/")) unauthorizedHandler?.();
  throw new ApiError(message, response.status, retryAfter);
}

/**
 * Lädt die Bibliothek. Mit dem ETag des letzten Stands antwortet der Server
 * bei unveränderten Daten nur mit 304; dann kommt `null` zurück.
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

/** Fehlermeldung für die Anzeige. */
export function errorText(error: unknown): string {
  return error instanceof ApiError ? error.message : "Server nicht erreichbar";
}

export interface AuthStatus {
  authenticated: boolean;
  /** Können sich neue Benutzer selbst ein Konto erstellen? */
  registration: boolean;
  username?: string;
}

/** Bestätigung heikler Kontoaktionen mit Passwort und Code. */
export interface Confirmation {
  password: string;
  code: string;
}

export interface Registration extends TotpSetup {
  /** Für die Bestätigung, läuft nach 15 Minuten ab. */
  token: string;
}

/**
 * Ort in der Bibliothek: ein Ordner, sonst „Unsortiert“ der Gruppe
 * (`group_id`) oder das eigene „Unsortiert“ (beides `null`).
 */
export interface Place {
  folder_id: number | null;
  group_id: number | null;
}

function parentFields(place: Place) {
  const { folder_id, group_id } = placeFields(place);
  return { parent_id: folder_id, group_id };
}

/** `group_id` nur mitschicken, wenn kein Ordner angegeben ist. */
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
  /** Leer = Titel wieder automatisch von der Seite übernehmen. */
  title?: string;
  place?: Place;
  favorite?: boolean;
}

export interface FolderChanges {
  name?: string;
  /** Neuer übergeordneter Ordner; `folder_id: null` = oberste Ebene des Bereichs. */
  parent?: Place;
  /** `null` = Standard-Symbol. */
  icon?: string | null;
  /** `null` = Akzentfarbe. */
  color?: string | null;
}

export type BulkAction =
  | { action: "move"; place: Place }
  | { action: "delete" }
  | { action: "favorite" }
  | { action: "unfavorite" };

/** `move`: Inhalt in den übergeordneten Ordner, `delete`: mitlöschen. */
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
  /** Antwortet immer gleich, ob es den Namen gibt oder nicht. */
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
  /** Reihenfolge einer Ebene; Ordner aus anderen Ebenen werden dorthin verschoben. */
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
