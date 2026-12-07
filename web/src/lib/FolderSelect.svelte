<script lang="ts">
  import type { Place } from "./api";
  import { folderOptions, placeFromKey, placeKey, type Tree } from "./library";

  interface Props {
    tree: Tree;
    /** Selected place: a folder or the folderless place of a space. */
    value: Place;
    /** Folders that may not be chosen (e.g. the folder itself and its subfolders). */
    exclude?: Set<number>;
    /** Label for "no folder" (per space). */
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
