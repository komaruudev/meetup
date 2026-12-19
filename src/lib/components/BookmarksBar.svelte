<script module lang="ts">
  import type { ProjectBookmark } from "../types";
  // A remounted project waits for its previous write before reading SQLite again.
  const pendingWrites = new Map<string, Promise<ProjectBookmark[]>>();
</script>

<script lang="ts">
  import { tick } from "svelte";
  import { labelProjectBookmark, listProjectBookmarks, setProjectBookmark } from "../api";
  import { findBookmarks, formatBookmarkList, formatBookmarkTime } from "../format";
  import { appStore } from "../state.svelte";

  let { projectId, utteranceStartMs = null }: { projectId: string; utteranceStartMs?: number | null } = $props();
  let bookmarks = $state.raw<ProjectBookmark[]>([]);
  let searchOpen = $state(false);
  let bookmarkQuery = $state("");
  let bookmarkSearchInput = $state<HTMLInputElement | null>(null);
  let bookmarkSearchToggle = $state<HTMLButtonElement | null>(null);
  let visibleBookmarks = $derived(searchOpen ? findBookmarks(bookmarks, bookmarkQuery) : bookmarks);
  let editingPosition = $state<number | null>(null);
  let labelDraft = $state("");
  let labelInput = $state<HTMLInputElement | null>(null);
  let labelTooLong = $derived([...labelDraft.trim()].length > 80);
  let loading = $state(true);
  let saving = $state(false);
  let error = $state("");
  let mounted = false;
  let utteranceBookmarked = $derived(
    utteranceStartMs !== null && bookmarks.some((bookmark) => bookmark.positionMs === utteranceStartMs),
  );

  let neighbors = $derived.by(() => {
    const current = appStore.currentTimeMs;
    let previous: number | null = null;
    let next: number | null = null;
    for (const { positionMs: position } of bookmarks) {
      if (position < current) previous = position;
      else if (position > current) {
        next = position;
        break;
      }
    }
    return { previous, next };
  });

  function isCurrent(id: string): boolean {
    return mounted && appStore.activeProject?.summary.id === id;
  }

  async function load(id: string) {
    loading = true;
    error = "";
    try {
      await pendingWrites.get(id)?.catch(() => undefined);
      if (!isCurrent(id)) return;
      const loaded = await listProjectBookmarks(id);
      if (isCurrent(id)) bookmarks = loaded;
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

  async function writeBookmarks(update: (id: string) => Promise<ProjectBookmark[]>): Promise<boolean> {
    const id = projectId;
    if (loading || saving || !isCurrent(id)) return false;
    saving = true;
    error = "";
    const write = update(id);
    pendingWrites.set(id, write);
    try {
      const saved = await write;
      if (!isCurrent(id)) return false;
      bookmarks = saved;
      if (!saved.some((bookmark) => bookmark.positionMs === editingPosition)) editingPosition = null;
      return true;
    } catch {
      if (isCurrent(id)) error = "не удалось обновить закладки";
      return false;
    } finally {
      if (pendingWrites.get(id) === write) pendingWrites.delete(id);
      if (isCurrent(id)) saving = false;
    }
  }

  function setBookmark(positionMs: number, bookmarked: boolean) {
    return writeBookmarks((id) => setProjectBookmark(id, positionMs, bookmarked));
  }

  async function editLabel(bookmark: ProjectBookmark) {
    if (loading || saving || !isCurrent(projectId)) return;
    editingPosition = bookmark.positionMs;
    labelDraft = bookmark.label ?? "";
    await tick();
    if (editingPosition === bookmark.positionMs) {
      labelInput?.focus();
      labelInput?.select();
    }
  }

  async function saveLabel(event: SubmitEvent) {
    event.preventDefault();
    const position = editingPosition;
    if (position === null || labelTooLong) return;
    const label = labelDraft.trim();
    const saved = await writeBookmarks((id) => labelProjectBookmark(id, position, label));
    if (saved && editingPosition === position) editingPosition = null;
  }

  function addCurrentBookmark() {
    const positionMs = appStore.currentTimeMs;
    if (!Number.isSafeInteger(positionMs) || positionMs < 0) return;
    void setBookmark(positionMs, true);
  }

  function addUtteranceBookmark() {
    const position = utteranceStartMs;
    if (position === null || !Number.isSafeInteger(position) || position < 0 || utteranceBookmarked) return;
    void setBookmark(position, true);
  }

  function seekToBookmark(positionMs: number | null) {
    if (positionMs !== null && !loading && isCurrent(projectId)) {
      appStore.requestSeek(positionMs);
    }
  }

  function closeBookmarkSearch() {
    searchOpen = false;
    bookmarkQuery = "";
    bookmarkSearchToggle?.focus();
  }

  async function toggleBookmarkSearch() {
    if (searchOpen) {
      closeBookmarkSearch();
      return;
    }
    searchOpen = true;
    await tick();
    if (searchOpen) bookmarkSearchInput?.focus();
  }

  function handleBookmarkSearchKey(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || event.repeat ||
        event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closeBookmarkSearch();
      return;
    }
    if (event.key !== "Enter" || loading || saving || !bookmarkQuery.trim() ||
        visibleBookmarks.length !== 1 || !isCurrent(projectId)) return;
    event.preventDefault();
    seekToBookmark(visibleBookmarks[0].positionMs);
  }

  async function copyBookmarks(matchesOnly: boolean) {
    const id = projectId;
    const query = bookmarkQuery;
    const source = matchesOnly ? visibleBookmarks : bookmarks;
    if (loading || source.length === 0 || !isCurrent(id) ||
        (matchesOnly && (!searchOpen || !query.trim()))) return;
    const text = formatBookmarkList(source);
    const stillCurrent = () => isCurrent(id) && (!matchesOnly || (searchOpen && bookmarkQuery === query));
    try {
      await navigator.clipboard.writeText(text);
      if (stillCurrent()) {
        appStore.showToast(matchesOnly ? "найденные закладки скопированы" : "список закладок скопирован", "success");
      }
    } catch {
      if (stillCurrent()) appStore.showToast("не удалось скопировать закладки", "error");
    }
  }
</script>

<div class="shrink-0 border-b border-white/[0.07] px-4 py-2">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <div class="flex items-center gap-1.5">
      <h3 class="text-[12px] text-[#9AA0A6]">закладки</h3>
      {#if bookmarks.length > 0}
        <div class="flex items-center gap-0.5">
          <button
            type="button"
            onclick={() => seekToBookmark(neighbors.previous)}
            disabled={loading || neighbors.previous === null}
            title="предыдущая закладка"
            aria-label="предыдущая закладка"
            class="rounded-full px-2 py-0.5 text-[13px] text-[#A8C7FA] hover:bg-white/[0.08] disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer"
          >‹</button>
          <button
            type="button"
            onclick={() => seekToBookmark(neighbors.next)}
            disabled={loading || neighbors.next === null}
            title="следующая закладка"
            aria-label="следующая закладка"
            class="rounded-full px-2 py-0.5 text-[13px] text-[#A8C7FA] hover:bg-white/[0.08] disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer"
          >›</button>
        </div>
      {/if}
    </div>
    <div class="flex flex-wrap items-center gap-1.5">
      {#if bookmarks.length > 0}
        <button
          type="button"
          onclick={() => copyBookmarks(false)}
          disabled={loading}
          class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
        >{searchOpen && bookmarkQuery.trim() ? "копировать весь список" : "копировать список"}</button>
        <button
          type="button"
          bind:this={bookmarkSearchToggle}
          onclick={toggleBookmarkSearch}
          aria-expanded={searchOpen}
          aria-controls={searchOpen ? "bookmark-search" : undefined}
          class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer"
        >найти закладку</button>
      {/if}
      {#if utteranceStartMs !== null}
        <button
          type="button"
          onclick={addUtteranceBookmark}
          disabled={loading || saving || utteranceBookmarked}
          title={`закладка на ${formatBookmarkTime(utteranceStartMs)} без перемотки записи`}
          class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
        >{utteranceBookmarked ? "начало уже в закладках" : "закладка на начало реплики"}</button>
      {/if}
      <button
        type="button"
        onclick={addCurrentBookmark}
        disabled={loading || saving}
        class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
      >добавить закладку</button>
    </div>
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
  {#if searchOpen && bookmarks.length > 0}
    <div id="bookmark-search" role="search" aria-label="поиск закладок" class="mt-2 flex flex-wrap items-center gap-2">
      <input
        type="search"
        bind:this={bookmarkSearchInput}
        bind:value={bookmarkQuery}
        onkeydown={handleBookmarkSearchKey}
        aria-describedby={bookmarkQuery.trim() && visibleBookmarks.length === 1 ? "bookmark-search-shortcut" : undefined}
        aria-label="подпись или таймкод закладки"
        placeholder="подпись или таймкод"
        class="glass-input min-w-32 flex-1 rounded-full px-3 py-1 text-[12px]"
      />
      <span role="status" class="text-[11px] text-[#9AA0A6]">
        {visibleBookmarks.length === 0 ? "закладки не найдены" : `найдено: ${visibleBookmarks.length}`}
      </span>
      {#if bookmarkQuery.trim() && visibleBookmarks.length === 1}
        <span id="bookmark-search-shortcut" class="basis-full text-[11px] text-[#9AA0A6]">Enter — перейти к закладке</span>
      {/if}
      {#if bookmarkQuery.trim()}
        <button
          type="button"
          onclick={() => copyBookmarks(true)}
          disabled={loading || visibleBookmarks.length === 0}
          class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-40"
        >копировать найденные</button>
      {/if}
    </div>
  {/if}

  {#if editingPosition !== null}
    <form onsubmit={saveLabel} class="mt-2 flex flex-wrap items-center gap-1.5">
      <input
        type="text"
        bind:this={labelInput}
        bind:value={labelDraft}
        onkeydown={(event) => {
          if (event.key === "Escape" && !event.isComposing) {
            event.stopPropagation();
            editingPosition = null;
          }
        }}
        aria-label="подпись закладки"
        aria-invalid={labelTooLong}
        placeholder="например, решение"
        maxlength="160"
        disabled={saving}
        class="glass-input flex-1 min-w-32 rounded-full px-3 py-1 text-[12px]"
      />
      <button type="submit" disabled={saving || labelTooLong} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] disabled:opacity-40">
        сохранить
      </button>
      <button type="button" onclick={() => (editingPosition = null)} class="px-2 py-1 text-[12px] text-[#9AA0A6]">
        отменить
      </button>
      {#if labelTooLong}
        <p role="status" class="basis-full text-[11px] text-[#F28B82]">не больше 80 символов</p>
      {/if}
    </form>
  {/if}
  {#if visibleBookmarks.length > 0}
    <ul class="mt-2 flex max-h-20 flex-wrap gap-1.5 overflow-y-auto" aria-label="таймкоды закладок">
      {#each visibleBookmarks as bookmark (bookmark.positionMs)}
        {@const position = bookmark.positionMs}
        {@const label = formatBookmarkTime(position)}
        <li class="flex items-center rounded-full border border-white/[0.10] bg-white/[0.045]">
          <button
            type="button"
            onclick={() => seekToBookmark(position)}
            aria-label={bookmark.label ? `перейти к ${label}: ${bookmark.label}` : `перейти к ${label}`}
            title={bookmark.label ?? undefined}
            class="flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[11px] text-[#A8C7FA] hover:bg-white/[0.08] cursor-pointer"
          >
            <span class="font-mono-tabular">{label}</span>
            {#if bookmark.label}<span class="max-w-32 truncate text-[#E8EAED]">{bookmark.label}</span>{/if}
          </button>
          <button
            type="button"
            onclick={() => editLabel(bookmark)}
            disabled={loading || saving}
            title="изменить подпись закладки"
            aria-label={`изменить подпись закладки ${label}`}
            class="rounded-full px-1.5 py-1 text-[12px] text-[#9AA0A6] hover:text-[#A8C7FA] cursor-pointer disabled:opacity-50"
          >✎</button>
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
