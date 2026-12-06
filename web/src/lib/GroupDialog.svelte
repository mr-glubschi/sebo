<script lang="ts">
  import { api, errorText } from "./api";
  import type { GroupInfo } from "./bindings/GroupInfo";
  import Modal from "./Modal.svelte";
  import { toasts } from "./toast.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  type Mode = { kind: "create" } | { kind: "rename"; group: GroupInfo } | { kind: "invite"; group: GroupInfo };

  interface Props {
    mode: Mode;
    onclose: () => void;
    /** Nach einer Änderung; bei „create“ mit der neuen Gruppe. */
    onchanged: (group?: GroupInfo) => void;
  }

  let { mode, onclose, onchanged }: Props = $props();

  // Startwert einmalig aus den Props übernehmen.
  let value = $state((() => (mode.kind === "rename" ? mode.group.name : ""))());
  let busy = $state(false);
  let error = $state("");

  const title = $derived(
    mode.kind === "create"
      ? "Neue Gruppe"
      : mode.kind === "rename"
        ? "Gruppe umbenennen"
        : `In „${mode.group.name}“ einladen`,
  );

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = "";
    try {
      if (mode.kind === "create") {
        const group = await api.createGroup(value.trim());
        toasts.show(`Gruppe „${group.name}“ erstellt`);
        onchanged(group);
      } else if (mode.kind === "rename") {
        await api.renameGroup(mode.group.id, value.trim());
        onchanged();
      } else {
        await api.invite(mode.group.id, value);
        // Bewusst ohne Rückmeldung, ob es den Namen gibt.
        toasts.show(`Einladung an „${value}“ verschickt, falls es dieses Konto gibt.`);
        onchanged();
      }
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
    {#if mode.kind === "invite"}
      <UsernameInput bind:value autocomplete="off" autofocus />
      <p class="hint">Mitglieder: {mode.group.members.join(", ")}</p>
      <p class="hint">
        Alle Mitglieder sind gleichberechtigt: Wer annimmt, kann alles in der Gruppe ändern, löschen
        und weitere Leute einladen. Ob die Einladung angenommen wird, siehst du an der Mitgliederliste.
      </p>
    {:else}
      <label>
        Name
        <!-- svelte-ignore a11y_autofocus -->
        <input type="text" bind:value maxlength="200" required autofocus />
      </label>
      {#if mode.kind === "create"}
        <p class="hint">
          Eine Gruppe ist ein gemeinsamer Bereich mit eigenen Ordnern und Links. Danach kannst du
          andere über ihren Benutzernamen einladen.
        </p>
      {/if}
    {/if}
    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
    <div class="actions">
      <button type="submit" disabled={busy}>
        {mode.kind === "create" ? "Erstellen" : mode.kind === "rename" ? "Umbenennen" : "Einladen"}
      </button>
      <button type="button" class="secondary" onclick={onclose}>Abbrechen</button>
    </div>
  </form>
</Modal>

<style>
  form {
    display: grid;
    gap: 1rem;
  }

  form :global(label) {
    display: grid;
    gap: 0.35rem;
    font-size: 0.9rem;
  }

  p {
    margin: 0;
  }

  .hint {
    color: var(--muted);
    font-size: 0.85rem;
  }

  .error {
    color: var(--danger);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
