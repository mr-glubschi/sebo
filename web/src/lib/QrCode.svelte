<script lang="ts">
  import type { QrMatrix } from "./bindings/QrMatrix";
  import { qrPath } from "./qr";

  let { qr, label }: { qr: QrMatrix; label: string } = $props();

  /** Quiet zone around the code (4 modules per the standard). */
  const QUIET = 4;
  const path = $derived(qrPath(qr));
  const size = $derived(qr.size + 2 * QUIET);
</script>

<!-- Dark on light, regardless of the theme: scanners expect that. -->
<svg
  viewBox="{-QUIET} {-QUIET} {size} {size}"
  role="img"
  aria-label={label}
  shape-rendering="crispEdges"
>
  <rect x={-QUIET} y={-QUIET} width={size} height={size} class="background" />
  <path d={path} class="modules" />
</svg>

<style>
  svg {
    display: block;
    width: min(100%, 15rem);
    height: auto;
    margin: 0 auto;
    border-radius: calc(var(--radius) - 4px);
  }

  .background {
    fill: var(--icon-bg);
  }

  .modules {
    fill: var(--shadow);
  }
</style>
