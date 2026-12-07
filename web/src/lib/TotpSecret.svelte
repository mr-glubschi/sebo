<script lang="ts">
  import type { TotpSetup } from "./bindings/TotpSetup";
  import QrCode from "./QrCode.svelte";

  let { setup }: { setup: TotpSetup } = $props();

  // In groups of four so it can be typed in.
  const grouped = $derived(setup.secret.match(/.{1,4}/g)?.join(" ") ?? setup.secret);
</script>

<div class="secret">
  <p>Scan the QR code with an authenticator app (e.g. Aegis, 2FAS, Google Authenticator).</p>
  <QrCode qr={setup.qr} label="QR code for the authenticator app" />
  <details>
    <summary>Can't scan the QR code?</summary>
    <p>Enter this key in the app manually (time-based, 6 digits, 30 seconds):</p>
    <code>{grouped}</code>
  </details>
</div>

<style>
  .secret {
    display: grid;
    gap: 0.75rem;
  }

  p {
    margin: 0;
  }

  details p {
    margin: 0.5rem 0;
    font-size: 0.9rem;
  }

  code {
    display: block;
    font-size: 1rem;
    letter-spacing: 0.05em;
    overflow-wrap: anywhere;
    user-select: all;
  }
</style>
