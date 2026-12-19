<script module lang="ts">
  // A remounted project waits for its previous write before reading SQLite again.
  const pendingWrites = new Map<string, Promise<number[]>>();
</script>

<script lang="ts">
  import { listProjectBookmarks, setProjectBookmark } from "../api";
  import { formatTimestamp } from "../format";
  import { appStore } from "../state.svelte";

  let { projectId }: { projectId: string } = $props();
  let positions = $state.raw<number[]>([]);
  let loading = $state(true);
  let saving = $state(false);
  let error = $state("");
  let mounted = false;

  function isCurrent(id: string): boolean {
    return mounted && appStore.activeProject?.summary.id === id;
  }

  async function load(id: string) {
    loading = true;
    error = "";
    try {
      await pendingWrites.get(id)?.catch(() => undefined);
      if (!isCurrent(id)) return;
      const bookmarks = await listProjectBookmarks(id);
      if (isCurrent(id)) positions = bookmarks;
    } catch {
      if (isCurrent(id)) error = "не удалось загрузить закладки";
    } finally {
      if (isCurrent(id)) loading = false;
    }
  }

  $effect(() => {
    mounted = true;
    void load(projectId);
    return () => { mounted = false; };
  });

  async function setBookmark(positionMs: number, bookmarked: boolean) {
    const id = projectId;
    if (loading || saving || !isCurrent(id)) return;
    saving = true;
    error = "";
    const write = setProjectBookmark(id, positionMs, bookmarked);
    pendingWrites.set(id, write);
    try {
      const bookmarks = await write;
      if (isCurrent(id)) positions = bookmarks;
    } catch {
      if (isCurrent(id)) error = "не удалось обновить закладки";
    } finally {
      if (pendingWrites.get(id) === write) pendingWrites.delete(id);
      if (isCurrent(id)) saving = false;
    }
  }

  function addCurrentBookmark() {
    const positionMs = appStore.currentTimeMs;
    if (!Number.isSafeInteger(positionMs) || positionMs < 0) return;
    void setBookmark(positionMs, true);
  }

  function formatPosition(positionMs: number): string {
    return `${formatTimestamp(positionMs)}.${String(positionMs % 1000).padStart(3, "0")}`;
  }
</script>

<div class="shrink-0 border-b border-white/[0.07] px-4 py-2">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h3 class="text-[12px] text-[#9AA0A6]">закладки</h3>
    <button
      type="button"
      onclick={addCurrentBookmark}
      disabled={loading || saving}
      class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
    >
      добавить закладку
    </button>
  </div>
  {#if error}
    <div class="mt-1 flex items-center gap-2 text-[12px]">
      <span role="status" class="text-[#F28B82]">{error}</span>
      <button
        type="button"
        onclick={() => load(projectId)}
        class="text-[#A8C7FA] cursor-pointer"
      >обновить</button>
    </div>
  {/if}
  {#if positions.length > 0}
    <ul class="mt-2 flex max-h-20 flex-wrap gap-1.5 overflow-y-auto" aria-label="таймкоды закладок">
      {#each positions as position (position)}
        {@const label = formatPosition(position)}
        <li class="flex items-center rounded-full border border-white/[0.10] bg-white/[0.045]">
          <button
            type="button"
            onclick={() => appStore.requestSeek(position)}
            aria-label={`перейти к ${label}`}
            class="rounded-full px-2.5 py-1 font-mono-tabular text-[11px] text-[#A8C7FA] hover:bg-white/[0.08] cursor-pointer"
          >{label}</button>
          <button
            type="button"
            onclick={() => setBookmark(position, false)}
            aria-label={`удалить закладку ${label}`}
            disabled={loading || saving}
            class="rounded-full px-2 py-1 text-[12px] text-[#9AA0A6] hover:text-[#F28B82] cursor-pointer disabled:opacity-50"
          >×</button>
        </li>
      {/each}
    </ul>
  {/if}
</div>
