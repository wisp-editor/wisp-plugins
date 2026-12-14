<script lang="ts">
  import { onMount } from "svelte";
  import type { PageProps } from "./$types";
  let { data }: PageProps = $props();
  const title = $derived(data.title);
  onMount(() => {
    document.title = title;
  });
</script>

<h1>{title}</h1>
