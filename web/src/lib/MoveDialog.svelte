<script lang="ts">
  import { api, errorText, type Place } from "./api";
  import type { Bookmark } from "./bindings/Bookmark";
  import FolderSelect from "./FolderSelect.svelte";
  import {
    bookmarkPlace,
    parentPlace,
    PERSONAL,
    placeKey,
    placeName,
    samePlace,
    subtree,
    type Tree,
  } from "./library";
  import Modal from "./Modal.svelte";
  import { toasts } from "./toast.svelte";

  interface Props {
    tree: Tree;
    bookmarks: Bookmark[];
    /** What is being moved. */
    kind: "bookmark" | "folder";
    ids: number[];
    onclose: () => void;
    onchanged: () => void;
  }

  let { tree, bookmarks, kind, ids, onclose, onchanged }: Props = $props();

  // Preselection: the common place if all are in the same one.
  const initial = ((): Place => {
    const places =
      kind === "bookmark"
        ? bookmarks.filter((b) => ids.includes(b.id)).map(bookmarkPlace)
        : ids.flatMap((id) => {
            const folder = tree.byId.get(id);
            return folder ? [parentPlace(tree, folder)] : [];
          });
    const keys = new Set(places.map(placeKey));
    return keys.size === 1 && places[0] ? places[0] : PERSONAL;
  })();

  let target = $state<Place>(initial);
  let busy = $state(false);
  let error = $state("");

  // Folders not into themselves or one of their subfolders.
  const exclude = $derived.by(() => {
    const result = new Set<number>();
    if (kind === "folder") {
      for (const id of ids) for (const folder of subtree(tree, id)) result.add(folder);
    }
    return result;
  });

  const title = $derived(
    ids.length === 1
      ? kind === "bookmark"
        ? "Move bookmark"
        : "Move folder"
      : `Move ${ids.length} ${kind === "bookmark" ? "bookmarks" : "folders"}`,
  );

  function targetName() {
    return placeName(tree, target, kind === "bookmark" ? "Unsorted" : "top level");
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = "";
    try {
      if (kind === "bookmark") {
        const [only] = ids;
        if (ids.length === 1 && only !== undefined) {
          await api.updateBookmark(only, { place: target });
        } else {
          await api.bulkBookmarks(ids, { action: "move", place: target });
        }
      } else {
        for (const id of ids) {
          const folder = tree.byId.get(id);
          if (folder && !samePlace(parentPlace(tree, folder), target)) {
            await api.updateFolder(id, { parent: target });
          }
        }
      }
      toasts.show(
        `${ids.length === 1 ? "Moved" : `${ids.length} moved`} → ${targetName()}`,
      );
      onchanged();
      onclose();
    } catch (e) {
      error = errorText(e);
      onchanged();
    } finally {
      busy = false;
    }
  }
</script>

<Modal {title} {onclose}>
  <form onsubmit={submit}>
    <FolderSelect
      {tree}
      bind:value={target}
      {exclude}
      label="To"
      noneLabel={kind === "bookmark" ? "Unsorted" : "Top level"}
    />
    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
    <div class="actions">
      <!-- svelte-ignore a11y_autofocus -->
      <button type="submit" disabled={busy} autofocus>Move</button>
      <button type="button" class="secondary" onclick={onclose}>Cancel</button>
    </div>
  </form>
</Modal>

<style>
  form {
    display: grid;
    gap: 1rem;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
