<script lang="ts">
  import { api, errorText, type Registration } from "./api";
  import TotpSecret from "./TotpSecret.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  interface Props {
    onSuccess: (recoveryCodes: string[]) => void;
    oncancel: () => void;
  }

  let { onSuccess, oncancel }: Props = $props();

  /** Ab Schritt 2: Geheimnis für die App; das Konto entsteht erst mit dem Code. */
  let pending = $state<Registration | null>(null);
  let username = $state("");
  let password = $state("");
  let repeat = $state("");
  let code = $state("");
  let error = $state("");
  let busy = $state(false);

  const MIN_PASSWORD = 12;

  async function start(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    if (password !== repeat) {
      error = "Die Passwörter stimmen nicht überein.";
      return;
    }
    busy = true;
    error = "";
    try {
      pending = await api.register(username, password);
      password = "";
      repeat = "";
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function confirm(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !pending) return;
    busy = true;
    error = "";
    try {
      const result = await api.confirmRegistration(pending.token, code);
      onSuccess(result.recovery_codes);
    } catch (e) {
      error = errorText(e);
      code = "";
    } finally {
      busy = false;
    }
  }
</script>

<main class="card">
  <h1>Konto erstellen</h1>

  {#if !pending}
    <form onsubmit={start}>
      <UsernameInput bind:value={username} autofocus />
      <p class="hint">3–32 Zeichen: Kleinbuchstaben, Ziffern sowie . _ -</p>

      <label>
        Passwort (mindestens {MIN_PASSWORD} Zeichen)
        <input
          type="password"
          bind:value={password}
          autocomplete="new-password"
          minlength={MIN_PASSWORD}
          maxlength="1024"
          required
        />
      </label>
      <label>
        Passwort wiederholen
        <input type="password" bind:value={repeat} autocomplete="new-password" required />
      </label>

      {#if error}
        <p class="error" role="alert">{error}</p>
      {/if}

      <div class="actions">
        <button type="submit" disabled={busy}>{busy ? "Weiter …" : "Weiter"}</button>
        <button type="button" class="secondary" onclick={oncancel}>Zurück zur Anmeldung</button>
      </div>
    </form>
  {:else}
    <form onsubmit={confirm}>
      <p>
        Die Zwei-Faktor-Authentifizierung ist Pflicht. Das Konto <strong>{username}</strong> wird erst
        angelegt, wenn du einen Code aus der App bestätigst (innerhalb von 15 Minuten).
      </p>
      <TotpSecret setup={pending} />
      <label>
        Code aus der App
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          bind:value={code}
          autocomplete="one-time-code"
          inputmode="numeric"
          maxlength="16"
          autofocus
          required
        />
      </label>

      {#if error}
        <p class="error" role="alert">{error}</p>
      {/if}

      <div class="actions">
        <button type="submit" disabled={busy}>{busy ? "Prüfe …" : "Konto erstellen"}</button>
        <button type="button" class="secondary" onclick={oncancel}>Abbrechen</button>
      </div>
    </form>
  {/if}
</main>

<style>
  .card {
    width: min(100%, 26rem);
    margin: 6vh auto 0;
    padding: 2rem 1.5rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  h1 {
    margin: 0 0 1.5rem;
    font-size: 1.4rem;
  }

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
    margin-top: -0.6rem;
    color: var(--muted);
    font-size: 0.8rem;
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
