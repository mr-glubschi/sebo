<script lang="ts">
  import type { Place } from "./api";
  import { folderOptions, placeFromKey, placeKey, type Tree } from "./library";

  interface Props {
    tree: Tree;
    /** Gewählter Ort: Ordner oder der Ort ohne Ordner eines Bereichs. */
    value: Place;
    /** Ordner, die nicht gewählt werden dürfen (z. B. der Ordner selbst und seine Unterordner). */
    exclude?: Set<number>;
    /** Beschriftung für „kein Ordner“ (je Bereich). */
    noneLabel: string;
    label: string;
  }

  let { tree, value = $bindable(), exclude, noneLabel, label }: Props = $props();

  const options = $derived(folderOptions(tree, noneLabel, exclude));
</script>

<label>
  {label}
  <select
    value={placeKey(value)}
    onchange={(event) => (value = placeFromKey(tree, event.currentTarget.value))}
  >
    {#each options as option (option.key)}
      <option value={option.key}>{"   ".repeat(option.depth)}{option.name}</option>
    {/each}
  </select>
</label>
