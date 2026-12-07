<script lang="ts">
  interface Props {
    codes: string[];
    onDone: () => void;
    /** Own page (card); otherwise embedded, e.g. in a dialog. */
    page?: boolean;
  }

  let { codes, onDone, page = true }: Props = $props();

  let saved = $state(false);
  let copied = $state(false);

  const text = $derived(
    `SEBO recovery codes\nEach code works exactly once.\n\n${codes.join("\n")}\n`,
  );

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      copied = true;
    } catch {
      copied = false;
    }
  }

  function download() {
    const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = "sebo-recovery-codes.txt";
    link.click();
    URL.revokeObjectURL(url);
  }
</script>

<svelte:element this={page ? "main" : "div"} class="codes" class:card={page}>
  {#if page}<h1>Recovery codes</h1>{/if}
  <p>
    Two-factor authentication is set up. Keep these codes in a safe place. They let you in if
    you lose access to your authenticator app. Each code works exactly once.
    <strong>They are only shown now.</strong>
  </p>

  <ol>
    {#each codes as code (code)}
      <li><code>{code}</code></li>
    {/each}
  </ol>

  <div class="actions">
    <button type="button" class="secondary" onclick={copy}>{copied ? "Copied" : "Copy"}</button>
    <button type="button" class="secondary" onclick={download}>Save as file</button>
  </div>

  <label class="confirm">
    <input type="checkbox" bind:checked={saved} />
    I have saved the codes.
  </label>

  <button type="button" disabled={!saved} onclick={onDone}>Continue</button>
</svelte:element>

<style>
  .codes {
    display: grid;
    gap: 1rem;
  }

  .card {
    width: min(100%, 28rem);
    margin: 6vh auto 0;
    padding: 2rem 1.5rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  h1 {
    margin: 0;
    font-size: 1.4rem;
  }

  p {
    margin: 0;
  }

  ol {
    margin: 0;
    padding-left: 2rem;
    columns: 2;
    column-gap: 2rem;
  }

  li {
    padding: 0.2rem 0;
  }

  code {
    font-size: 1rem;
    letter-spacing: 0.03em;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .confirm {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }

  @media (max-width: 26rem) {
    ol {
      columns: 1;
    }
  }
</style>
