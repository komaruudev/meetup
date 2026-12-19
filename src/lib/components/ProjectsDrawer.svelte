<script lang="ts">
  import { listProjectPins, searchTranscripts, setProjectPin } from "../api";
  import { formatRelativeDate, formatTimestamp, recordingKind, type RecordingKind } from "../format";
  import { sortProjectRows, type ProjectOrder } from "../project-order";
  import { appStore } from "../state.svelte";
  import type { SearchHit } from "../types";

  type SearchResult =
    | { query: string; status: "success"; hits: SearchHit[] }
    | { query: string; status: "error" };

  let query = $state("");
  let searchScope = $state<"transcripts" | "titles">("transcripts");
  let summaryFilter = $state<"all" | "ready" | "missing">("all");
  let mediaFilter = $state<"all" | RecordingKind>("all");
  let hasProjectFilters = $derived(summaryFilter !== "all" || mediaFilter !== "all");
  let projectOrder = $state<ProjectOrder>("recent");
  let normalizedQuery = $derived(query.trim());
  let searchingTranscripts = $derived(searchScope === "transcripts");
  let pinnedIds = $state.raw<Set<string>>(new Set());
  let pinsReady = $state(false);
  let pinError = $state(false);
  let savingPin = $state(false);
  let visibleProjects = $derived.by(() => {
    const needle = searchingTranscripts ? "" : normalizedQuery.normalize().toLocaleLowerCase("ru-RU");
    const projects = needle || hasProjectFilters
      ? appStore.projects.filter((project) => {
        if (summaryFilter !== "all" && project.hasAiSummary !== (summaryFilter === "ready")) return false;
        if (mediaFilter !== "all" && recordingKind(project.mediaPath) !== mediaFilter) return false;
        return !needle || project.title.normalize().toLocaleLowerCase("ru-RU").includes(needle);
      })
      : appStore.projects;
    return sortProjectRows(projects, pinnedIds, projectOrder);
  });

  $effect(() => {
    if (!appStore.projectsOpen || pinsReady) return;
    let active = true;
    pinError = false;
    void listProjectPins().then((ids) => {
      if (!active) return;
      pinnedIds = new Set(ids);
      pinsReady = true;
    }).catch(() => {
      if (active) pinError = true;
    });
    return () => { active = false; };
  });

  async function togglePin(projectId: string) {
    if (!pinsReady || savingPin) return;
    const pinned = !pinnedIds.has(projectId);
    savingPin = true;
    try {
      await setProjectPin(projectId, pinned);
      const next = new Set(pinnedIds);
      if (pinned) next.add(projectId);
      else next.delete(projectId);
      pinnedIds = next;
    } catch {
      appStore.showToast("не удалось обновить закрепление", "error");
    } finally {
      savingPin = false;
    }
  }
  let result = $state.raw<SearchResult | null>(null);
  let currentResult = $derived(searchingTranscripts && result?.query === normalizedQuery ? result : null);
  let currentHits = $derived(currentResult?.status === "success" ? currentResult.hits : []);
  let selection = $state.raw<{ hits: SearchHit[]; index: number } | null>(null);
  let activeIndex = $derived(selection?.hits === currentHits ? selection.index : -1);

  const searchResultsId = "projects-search-results";
  const resultId = (index: number) => `${searchResultsId}-${index}`;

  function handleSearchKeydown(event: KeyboardEvent) {
    if (
      event.defaultPrevented || event.isComposing || event.altKey || event.ctrlKey ||
      event.metaKey || event.shiftKey || currentHits.length === 0
    ) return;

    if (event.key === "Enter") {
      const hit = currentHits[activeIndex];
      if (!hit) return;
      event.preventDefault();
      void appStore.openProject(hit.projectId, hit.startMs);
      return;
    }

    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const lastIndex = currentHits.length - 1;
    const index = event.key === "ArrowDown"
      ? Math.min(lastIndex, activeIndex + 1)
      : activeIndex < 0 ? lastIndex : Math.max(0, activeIndex - 1);
    selection = { hits: currentHits, index };
    document.getElementById(resultId(index))?.scrollIntoView({ block: "nearest" });
  }

  $effect(() => {
    const q = normalizedQuery;
    const open = appStore.projectsOpen;
    const transcriptScope = searchingTranscripts;
    result = null;
    selection = null;
    if (!open || !q || !transcriptScope) return;

    let active = true;
    const isCurrent = () =>
      active && appStore.projectsOpen && searchingTranscripts && normalizedQuery === q;

    const timer = setTimeout(async () => {
      if (!isCurrent()) return;
      try {
        const hits = await searchTranscripts(q);
        if (isCurrent()) result = { query: q, status: "success", hits };
      } catch {
        if (isCurrent()) result = { query: q, status: "error" };
      }
    }, 180);

    return () => {
      active = false;
      clearTimeout(timer);
    };
  });
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && appStore.projectsOpen) {
      appStore.projectsOpen = false;
    }
  }}
/>

{#if appStore.projectsOpen}
  <button
    type="button"
    aria-label="закрыть проекты"
    onclick={() => (appStore.projectsOpen = false)}
    class="fixed inset-0 z-40 bg-black/45 cursor-default"
  ></button>

  <aside
    class="glass-floating fixed top-14 left-4 bottom-4 z-50 w-[380px] max-w-[90vw] rounded-[24px] flex flex-col overflow-hidden"
  >
    <div class="flex items-center justify-between px-5 py-4 border-b border-white/[0.08]">
      <h2 class="font-display text-[15px] font-medium text-[#E8EAED]">проекты и поиск</h2>
      <button
        type="button"
        onclick={() => (appStore.projectsOpen = false)}
        aria-label="закрыть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] calm-transition cursor-pointer"
      >
        <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" stroke-linecap="round" />
        </svg>
      </button>
    </div>

    <!-- Search transcript fragments or filter local project titles -->
    <div class="px-4 py-3 border-b border-white/[0.06] flex flex-col gap-2">
      <div role="group" aria-label="область поиска" class="glass-segment self-start rounded-full p-0.5 flex items-center gap-0.5">
        <button
          type="button"
          aria-pressed={searchingTranscripts}
          onclick={() => (searchScope = "transcripts")}
          class="rounded-full px-2.5 py-1 text-[11px] text-[#9AA0A6] hover:text-[#E8EAED] aria-pressed:bg-[#A8C7FA]/15 aria-pressed:text-[#A8C7FA] calm-transition cursor-pointer"
        >в расшифровках</button>
        <button
          type="button"
          aria-pressed={!searchingTranscripts}
          onclick={() => (searchScope = "titles")}
          class="rounded-full px-2.5 py-1 text-[11px] text-[#9AA0A6] hover:text-[#E8EAED] aria-pressed:bg-[#A8C7FA]/15 aria-pressed:text-[#A8C7FA] calm-transition cursor-pointer"
        >по названиям</button>
      </div>
      <div class="relative">
        <svg
          class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-[#9AA0A6]"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
        >
          <circle cx="7" cy="7" r="4.5" />
          <path d="M10.5 10.5L13.5 13.5" stroke-linecap="round" />
        </svg>
        <input
          type="text"
          bind:value={query}
          onkeydown={handleSearchKeydown}
          role={searchingTranscripts ? "combobox" : undefined}
          aria-label={searchingTranscripts ? "поиск по расшифровкам" : "поиск по названиям проектов"}
          aria-autocomplete={searchingTranscripts ? "list" : undefined}
          aria-expanded={searchingTranscripts ? currentHits.length > 0 : undefined}
          aria-controls={currentHits.length > 0 ? searchResultsId : undefined}
          aria-activedescendant={activeIndex >= 0 ? resultId(activeIndex) : undefined}
          placeholder={searchingTranscripts ? "поиск по всем расшифровкам" : "название проекта"}
          class="glass-input w-full rounded-full pl-8 pr-8 py-1.5 text-[13px] placeholder:text-[#9AA0A6]/70"
        />
        {#if query}
          <button
            type="button"
            onclick={() => (query = "")}
            aria-label="очистить поиск"
            class="absolute right-2.5 top-1/2 -translate-y-1/2 h-5 w-5 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] cursor-pointer"
          >
            <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
              <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke-linecap="round" />
            </svg>
          </button>
        {/if}
      </div>
    </div>

    {#if appStore.projects.length > 0 && !(searchingTranscripts && normalizedQuery)}
      <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-white/[0.06] px-4 py-2">
        <label for="project-summary-filter" class="text-[11px] text-[#9AA0A6]">саммари</label>
        <select
          id="project-summary-filter"
          bind:value={summaryFilter}
          class="glass-input rounded-full px-2.5 py-1 text-[12px] cursor-pointer"
        >
          <option value="all">все проекты</option>
          <option value="ready">с саммари</option>
          <option value="missing">без саммари</option>
        </select>
        <label for="project-order" class="text-[11px] text-[#9AA0A6]">порядок</label>
        <select
          id="project-order"
          bind:value={projectOrder}
          class="glass-input rounded-full px-2.5 py-1 text-[12px] cursor-pointer"
        >
          <option value="recent">недавние</option>
          <option value="title">по названию</option>
          <option value="shortest">сначала короткие</option>
          <option value="longest">сначала длинные</option>
        </select>
        <label for="project-media-type" class="text-[11px] text-[#9AA0A6]">тип файла</label>
        <select
          id="project-media-type"
          bind:value={mediaFilter}
          title="тип определяется по расширению файла"
          class="glass-input rounded-full px-2.5 py-1 text-[12px] cursor-pointer"
        >
          <option value="all">все типы</option>
          <option value="audio">аудио</option>
          <option value="video">видео</option>
          <option value="unknown">другой тип</option>
        </select>
      </div>
    {/if}

    <div class="flex-1 overflow-y-auto px-3 py-3 flex flex-col gap-1.5">
      {#if pinError && !(searchingTranscripts && normalizedQuery)}
        <p role="status" class="px-2 text-[11px] text-[#F28B82]">не удалось загрузить закрепления, откройте список снова</p>
      {/if}
      {#if searchingTranscripts && normalizedQuery.length > 0}
        <div class="px-2 pb-1 text-[11px] text-[#9AA0A6]">
          {#if !currentResult}
            ищем
          {:else if currentResult.status === "error"}
            не удалось выполнить поиск
          {:else}
            найдено фрагментов: {currentResult.hits.length}
          {/if}
        </div>
        {#if currentHits.length > 0}
          <div id={searchResultsId} role="listbox" aria-label="фрагменты расшифровок" class="flex flex-col gap-1.5">
            {#each currentHits as hit, index (hit.segmentId)}
              <button
                type="button"
                id={resultId(index)}
                role="option"
                tabindex="-1"
                aria-selected={index === activeIndex}
                onclick={() => appStore.openProject(hit.projectId, hit.startMs)}
                class={`w-full rounded-[16px] border px-3.5 py-2.5 text-left calm-transition cursor-pointer ${
                  index === activeIndex
                    ? "bg-[#A8C7FA]/11 border-[#A8C7FA]/32"
                    : "bg-white/[0.035] border-white/[0.07] hover:bg-white/[0.08]"
                }`}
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
          </div>
        {/if}
      {:else if appStore.projects.length === 0}
        <div class="py-12 text-center text-[13px] text-[#9AA0A6]">
          сохранённых митапов пока нет
        </div>
      {:else if visibleProjects.length === 0}
        <div role="status" class="py-12 text-center text-[13px] text-[#9AA0A6]">
          {hasProjectFilters ? "нет проектов по этим условиям" : "проекты не найдены"}
          {#if hasProjectFilters}
            <button type="button" onclick={() => { summaryFilter = "all"; mediaFilter = "all"; }} class="mx-auto mt-2 block text-[12px] text-[#A8C7FA] cursor-pointer">
              сбросить фильтры
            </button>
          {/if}
        </div>
      {:else}
        {#each visibleProjects as proj (proj.id)}
          {@const active = appStore.activeProject?.summary.id === proj.id}
          {@const pinned = pinnedIds.has(proj.id)}
          <div
            class={`group rounded-[16px] border px-3.5 py-3 calm-transition flex items-center justify-between gap-2 ${
              active
                ? "bg-[#A8C7FA]/11 border-[#A8C7FA]/32"
                : "bg-white/[0.03] border-white/[0.06] hover:bg-white/[0.06]"
            }`}
          >
            <button
              type="button"
              onclick={() => appStore.openProject(proj.id)}
              class="min-w-0 flex-1 text-left cursor-pointer"
            >
              <p class="text-[13.5px] text-[#E8EAED] truncate">{proj.title}</p>
              <div class="mt-1 text-[11px] text-[#9AA0A6] flex flex-wrap items-center gap-1.5">
                <span class="font-mono-tabular">{formatTimestamp(proj.durationMs)}</span>
                <span>·</span>
                <span>{formatRelativeDate(proj.updatedAt)}</span>
                {#if proj.extraPassCount > 0}
                  <span>·</span>
                  <span class="font-mono-tabular text-[#A8C7FA]">
                    прогонов: {1 + proj.extraPassCount}
                  </span>
                {/if}
                {#if proj.hasAiSummary}
                  <span>·</span>
                  <span class="text-[#81C995]">саммари</span>
                {/if}
              </div>
            </button>

            <button
              type="button"
              onclick={() => togglePin(proj.id)}
              disabled={!pinsReady || savingPin}
              aria-pressed={pinned}
              title={pinned ? "открепить проект" : "закрепить проект"}
              aria-label={`закрепление: ${proj.title}`}
              class="h-7 w-7 rounded-full flex items-center justify-center hover:bg-white/[0.08] text-[#9AA0A6] aria-pressed:text-[#A8C7FA] disabled:opacity-40 calm-transition cursor-pointer shrink-0"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M5 2.5h6l-1 4 2 2.5v1H4V9l2-2.5-1-4ZM8 10v3.5" />
              </svg>
            </button>
            <button
              type="button"
              onclick={() => appStore.removeProject(proj.id)}
              title="удалить проект"
              aria-label="удалить проект"
              class="opacity-0 group-hover:opacity-100 h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#F28B82] hover:bg-[#F28B82]/15 calm-transition cursor-pointer shrink-0"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" stroke-linecap="round" />
              </svg>
            </button>
          </div>
        {/each}
      {/if}
    </div>
  </aside>
{/if}
