<script lang="ts">
  import { searchTranscripts } from "../api";
  import { formatRelativeDate, formatTimestamp } from "../format";
  import { appStore } from "../state.svelte";
  import type { SearchHit } from "../types";

  let query = $state("");
  let hits = $state<SearchHit[]>([]);
  let searching = $state(false);
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    const q = query.trim();
    if (debounceTimer) clearTimeout(debounceTimer);
    if (!q) {
      hits = [];
      searching = false;
      return;
    }
    searching = true;
    debounceTimer = setTimeout(async () => {
      try {
        hits = await searchTranscripts(q);
      } catch {
        hits = [];
      } finally {
        searching = false;
      }
    }, 180);
  });
</script>

{#if appStore.projectsOpen}
  <!-- Quiet backdrop -->
  <button
    type="button"
    aria-label="закрыть проекты"
    onclick={() => (appStore.projectsOpen = false)}
    class="fixed inset-0 z-40 bg-black/40 cursor-default"
  ></button>

  <aside
    class="glass-floating fixed top-14 left-4 bottom-4 z-50 w-[370px] max-w-[90vw] rounded-3xl flex flex-col overflow-hidden"
  >
    <div class="flex items-center justify-between px-5 py-4 border-b border-white/[0.08]">
      <h2 class="font-display text-[15px] font-medium text-[#E8EAED]">проекты и поиск</h2>
      <button
        type="button"
        onclick={() => (appStore.projectsOpen = false)}
        aria-label="закрыть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
      >
        ×
      </button>
    </div>

    <!-- Global FTS5 search across all past meetups -->
    <div class="px-4 py-3 border-b border-white/[0.06]">
      <input
        type="text"
        bind:value={query}
        placeholder="поиск по всем расшифровкам"
        class="w-full rounded-full bg-white/[0.06] border border-white/10 px-3.5 py-2 text-[13px] text-[#E8EAED] placeholder:text-[#9AA0A6]/75 focus:border-[#A8C7FA]/50 outline-none calm-transition"
      />
    </div>

    <div class="flex-1 overflow-y-auto px-3 py-3 flex flex-col gap-2">
      {#if query.trim().length > 0}
        <div class="px-2 text-[11px] text-[#9AA0A6]">
          {searching ? "поиск..." : `найдено фрагментов: ${hits.length}`}
        </div>
        {#each hits as hit (hit.segmentId)}
          <button
            type="button"
            onclick={() => appStore.openProject(hit.projectId, hit.startMs)}
            class="w-full rounded-2xl bg-white/[0.04] border border-white/[0.07] hover:bg-white/[0.09] px-3.5 py-2.5 text-left calm-transition cursor-pointer"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="text-[12px] font-medium text-[#A8C7FA] truncate">
                {hit.projectTitle}
              </span>
              <span class="font-mono-tabular text-[11px] text-[#9AA0A6] shrink-0">
                {formatTimestamp(hit.startMs)}
              </span>
            </div>
            <p class="mt-1 text-[13px] text-[#E8EAED]/90 line-clamp-2 leading-snug">
              {hit.snippet}
            </p>
          </button>
        {/each}
      {:else if appStore.projects.length === 0}
        <div class="py-12 text-center text-[13px] text-[#9AA0A6]">
          сохранённых митапов пока нет
        </div>
      {:else}
        {#each appStore.projects as proj (proj.id)}
          {@const active = appStore.activeProject?.summary.id === proj.id}
          <div
            class={`group rounded-2xl border px-3.5 py-3 calm-transition flex items-center justify-between gap-2 ${
              active
                ? "bg-[#A8C7FA]/10 border-[#A8C7FA]/30"
                : "bg-white/[0.04] border-white/[0.07]"
            }`}
          >
            <button
              type="button"
              onclick={() => appStore.openProject(proj.id)}
              class="min-w-0 flex-1 text-left cursor-pointer"
            >
              <p class="text-[14px] text-[#E8EAED] truncate">{proj.title}</p>
              <p class="mt-0.5 text-[11px] text-[#9AA0A6] flex items-center gap-1.5">
                <span class="font-mono-tabular">{formatTimestamp(proj.durationMs)}</span>
                <span>·</span>
                <span>{formatRelativeDate(proj.updatedAt)}</span>
              </p>
            </button>

            <button
              type="button"
              onclick={() => appStore.removeProject(proj.id)}
              title="удалить проект"
              class="opacity-0 group-hover:opacity-100 h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#F28B82] hover:bg-[#F28B82]/15 calm-transition cursor-pointer shrink-0"
            >
              ×
            </button>
          </div>
        {/each}
      {/if}
    </div>
  </aside>
{/if}
