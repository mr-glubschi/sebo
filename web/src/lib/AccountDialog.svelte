<script lang="ts">
  import { api, errorText, type Confirmation } from "./api";
  import type { GroupInfo } from "./bindings/GroupInfo";
  import type { TotpSetup } from "./bindings/TotpSetup";
  import Modal from "./Modal.svelte";
  import RecoveryCodes from "./RecoveryCodes.svelte";
  import { toasts } from "./toast.svelte";
  import TotpSecret from "./TotpSecret.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  interface Props {
    username: string;
    groups: GroupInfo[];
    onclose: () => void;
    onrenamed: (username: string) => void;
    /** Konto gelöscht: zurück zur Anmeldung. */
    ondeleted: () => void;
  }

  let { username, groups, onclose, onrenamed, ondeleted }: Props = $props();

  type Step =
    | { kind: "menu" }
    | { kind: "username" }
    | { kind: "password" }
    | { kind: "totp" }
    | { kind: "totpConfirm"; setup: TotpSetup }
    | { kind: "totpCodes"; codes: string[] }
    | { kind: "delete" };

  let step = $state<Step>({ kind: "menu" });
  let newUsername = $state("");
  let newPassword = $state("");
  let repeat = $state("");
  let password = $state("");
  let code = $state("");
  let newCode = $state("");
  let error = $state("");
  let busy = $state(false);

  const MIN_PASSWORD = 12;

  /** Gruppen, in denen der Benutzer das letzte Mitglied ist. */
  const lastMemberOf = $derived(groups.filter((group) => group.members.length <= 1));

  function go(next: Step) {
    step = next;
    error = "";
    password = "";
    code = "";
    newCode = "";
    newPassword = "";
    repeat = "";
    newUsername = next.kind === "username" ? username : "";
  }

  function confirmation(): Confirmation {
    return { password, code };
  }

  async function run(action: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await action();
    } catch (e) {
      error = errorText(e);
      code = "";
      newCode = "";
    } finally {
      busy = false;
    }
  }

  function changeUsername(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const info = await api.changeUsername(newUsername, confirmation());
      toasts.show(`Benutzername geändert in „${info.username}“`);
      onrenamed(info.username);
      onclose();
    });
  }

  function changePassword(event: SubmitEvent) {
    event.preventDefault();
    if (newPassword !== repeat) {
      error = "Die neuen Passwörter stimmen nicht überein.";
      return;
    }
    run(async () => {
      await api.changePassword(newPassword, confirmation());
      toasts.show("Passwort geändert. Andere Geräte sind abgemeldet.");
      onclose();
    });
  }

  function startTotp(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const setup = await api.startTotp(confirmation());
      go({ kind: "totpConfirm", setup });
    });
  }

  function confirmTotp(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const result = await api.confirmTotp(newCode);
      go({ kind: "totpCodes", codes: result.recovery_codes });
    });
  }

  function deleteAccount(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      await api.deleteAccount(confirmation());
      ondeleted();
    });
  }

  const TITLES: Record<Step["kind"], string> = {
    menu: "Konto",
    username: "Benutzername ändern",
    password: "Passwort ändern",
    totp: "Zwei-Faktor neu einrichten",
    totpConfirm: "Zwei-Faktor neu einrichten",
    totpCodes: "Neue Wiederherstellungscodes",
    delete: "Konto löschen",
  };
</script>

{#snippet confirm()}
  <label>
    Aktuelles Passwort
    <input type="password" bind:value={password} autocomplete="current-password" required />
  </label>
  <label>
    Code aus der App oder Wiederherstellungscode
    <input
      type="text"
      bind:value={code}
      autocomplete="one-time-code"
      autocapitalize="characters"
      spellcheck="false"
      maxlength="64"
      required
    />
  </label>
{/snippet}

{#snippet actions(label: string, danger = false)}
  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  <div class="actions">
    <button type="submit" class:danger disabled={busy}>{label}</button>
    <button type="button" class="secondary" onclick={() => go({ kind: "menu" })}>Zurück</button>
  </div>
{/snippet}

<Modal title={TITLES[step.kind]} {onclose}>
  {#if step.kind === "menu"}
    <div class="menu">
      <p>Angemeldet als <strong>{username}</strong>.</p>
      <button type="button" class="secondary" onclick={() => go({ kind: "username" })}>
        Benutzername ändern
      </button>
      <button type="button" class="secondary" onclick={() => go({ kind: "password" })}>
        Passwort ändern
      </button>
      <button type="button" class="secondary" onclick={() => go({ kind: "totp" })}>
        Zwei-Faktor neu einrichten
      </button>
      <button type="button" class="secondary danger-text" onclick={() => go({ kind: "delete" })}>
        Konto löschen
      </button>
    </div>
  {:else if step.kind === "username"}
    <form onsubmit={changeUsername}>
      <UsernameInput bind:value={newUsername} label="Neuer Benutzername" autocomplete="off" />
      <p class="hint">
        Gruppen sehen den neuen Namen. Einladungen gehen künftig an den neuen Namen.
      </p>
      {@render confirm()}
      {@render actions("Ändern")}
    </form>
  {:else if step.kind === "password"}
    <form onsubmit={changePassword}>
      <label>
        Neues Passwort (mindestens {MIN_PASSWORD} Zeichen)
        <input
          type="password"
          bind:value={newPassword}
          autocomplete="new-password"
          minlength={MIN_PASSWORD}
          maxlength="1024"
          required
        />
      </label>
      <label>
        Neues Passwort wiederholen
        <input type="password" bind:value={repeat} autocomplete="new-password" required />
      </label>
      {@render confirm()}
      <p class="hint">Alle anderen Geräte werden abgemeldet.</p>
      {@render actions("Passwort ändern")}
    </form>
  {:else if step.kind === "totp"}
    <form onsubmit={startTotp}>
      <p>
        Für eine neue Authenticator-App oder neue Wiederherstellungscodes. Der bisherige Code gilt,
        bis der neue bestätigt ist. Danach werden alle anderen Geräte abgemeldet.
      </p>
      {@render confirm()}
      {@render actions("Weiter")}
    </form>
  {:else if step.kind === "totpConfirm"}
    <form onsubmit={confirmTotp}>
      <TotpSecret setup={step.setup} />
      <label>
        Code aus der App (neuer Eintrag)
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          bind:value={newCode}
          autocomplete="one-time-code"
          inputmode="numeric"
          maxlength="16"
          autofocus
          required
        />
      </label>
      {@render actions("Bestätigen")}
    </form>
  {:else if step.kind === "totpCodes"}
    <RecoveryCodes codes={step.codes} page={false} onDone={onclose} />
  {:else if step.kind === "delete"}
    <form onsubmit={deleteAccount}>
      <p>
        Das Konto <strong>{username}</strong> wird mit allen eigenen Ordnern, Bookmarks und Bildern
        endgültig gelöscht. Aus allen Gruppen trittst du aus.
      </p>
      {#if lastMemberOf.length > 0}
        <div class="warning" role="alert">
          <p>Du bist das letzte Mitglied dieser Gruppen. Sie werden mit allen Ordnern und Links endgültig gelöscht:</p>
          <ul>
            {#each lastMemberOf as group (group.id)}
              <li>{group.name}</li>
            {/each}
          </ul>
        </div>
      {/if}
      {@render confirm()}
      {@render actions("Konto endgültig löschen", true)}
    </form>
  {/if}
</Modal>

<style>
  form,
  .menu {
    display: grid;
    gap: 1rem;
  }

  .menu {
    gap: 0.5rem;
  }

  .menu p {
    margin-bottom: 0.5rem;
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

  .danger-text {
    color: var(--danger);
  }

  .warning {
    padding: 0.75rem 1rem;
    border-left: 3px solid var(--danger);
    background: var(--bg);
  }

  .warning ul {
    margin: 0.5rem 0 0;
    padding-left: 1.25rem;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
