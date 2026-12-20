<script lang="ts">
  import PassModelSelectors from "./PassModelSelectors.svelte";
  import { tick, untrack } from "svelte";
  import { formatTimestamp, formatTranscriptQuote, formatTranscriptQuotes, makeVocabularySuggestion, pluralizePasses, speakerTheme } from "../format";
  import { estimateSpeakerCoverage } from "../speaker-coverage";
  import { appStore } from "../state.svelte";
  import {
    ESTIMATED_TRANSCRIPT_ROW_HEIGHT,
    getTranscriptWindow,
    TRANSCRIPT_VIRTUALIZATION_THRESHOLD,
  } from "../transcript-window";
  import type { DialogueSegment } from "../types";
  import BookmarksBar from "./BookmarksBar.svelte";
  import ExportMenu from "./ExportMenu.svelte";
  import SummaryPane from "./SummaryPane.svelte";

  let scrollEl = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(640);

  // Inline speaker rename popover state
  let speakerRename = $state.raw<{ projectId: string; speakerId: number } | null>(null);
  let renamingSpeakerId = $derived(
    speakerRename && speakerRename.projectId === appStore.activeProject?.summary.id
      ? speakerRename.speakerId
      : null,
  );
  let speakerDraft = $state("");
  let speakerCorrection = $state.raw<{ projectId: string; segmentId: string; from: number } | null>(null);
  let replacement = $state<number | null>(null);
  let savingCorrection = $state(false);
  let wordEdit = $state.raw<{ projectId: string; segment: DialogueSegment } | null>(null);
  let editWordIndex = $state(0);
  let wordDraft = $state("");
  let savingWord = $state(false);
  let validWordDraft = $derived(
    wordDraft.trim().length > 0 && !/\s/.test(wordDraft.trim()) && [...wordDraft.trim()].length <= 80,
  );
  let replacementOptions = $derived(
    appStore.activeProject?.speakers.filter((speaker) => speaker.speakerId !== speakerCorrection?.from) ?? [],
  );

  let projectId = $derived(appStore.activeProject?.summary.id);
  let segments = $derived(appStore.activeProject?.segments ?? []);
  let speakerSelection = $state.raw<{ projectId: string; speakerId: number } | null>(null);
  let speakerIds = $derived.by(() => {
    const ids = new Set<number>();
    for (const segment of segments) ids.add(segment.speakerId);
    return [...ids].sort((a, b) => a - b);
  });
  let selectedSpeakerId = $derived(
    speakerSelection && speakerSelection.projectId === projectId &&
    speakerIds.includes(speakerSelection.speakerId) && speakerIds.length > 1
      ? speakerSelection.speakerId
      : null,
  );
  let normalizedSearch = $derived(appStore.searchQuery.trim().toLowerCase());
  let searchSelection = $state.raw<{ scope: string; segmentId: string } | null>(null);
  let searchScope = $derived(JSON.stringify([projectId, normalizedSearch, selectedSpeakerId]));
  let manualScrollRequest = 0;
  let overviewProject = $state<string | null>(null);
  let showingOverview = $derived(overviewProject !== null && overviewProject === projectId);
  let speakerCoverage = $derived(showingOverview ? estimateSpeakerCoverage(segments) : []);

  $effect.pre(() => {
    if (speakerSelection && selectedSpeakerId === null) speakerSelection = null;
    if (overviewProject !== null && overviewProject !== projectId) overviewProject = null;
    if (speakerRename && speakerRename.projectId !== projectId) speakerRename = null;
    if (speakerCorrection && speakerCorrection.projectId !== projectId) speakerCorrection = null;
    if (wordEdit && wordEdit.projectId !== projectId) wordEdit = null;
  });

  function selectSpeaker(value: string) {
    speakerSelection = value === "" || !projectId
      ? null
      : { projectId, speakerId: Number(value) };
  }
  let hasSegments = $derived(segments.length > 0);
  let hasExtraPasses = $derived((appStore.activeProject?.passes.length ?? 0) > 0);
  let canRunPasses = $derived(hasSegments && !appStore.pipeline.active);

  let filteredSegments = $derived.by(() => {
    const q = normalizedSearch;
    const id = selectedSpeakerId;
    if (!q && id === null) return segments;
    return segments.filter((seg) => {
      if (id !== null && seg.speakerId !== id) return false;
      if (!q || seg.text.toLowerCase().includes(q)) return true;
      const spkName = (
        appStore.speakerNameMap.get(seg.speakerId) ?? `спикер ${seg.speakerId}`
      ).toLowerCase();
      return spkName.includes(q);
    });
  });

  let searchIndex = $derived.by(() => {
    const selected = searchSelection;
    if (!selected || !normalizedSearch || selected.scope !== searchScope) return -1;
    return filteredSegments.findIndex((segment) => segment.id === selected.segmentId);
  });

  // Active segment index for current video playhead
  let activeIndex = $derived.by(() => {
    const t = appStore.currentTimeMs;
    const list = filteredSegments;
    for (let i = 0; i < list.length; i += 1) {
      if (t >= list[i].startMs && t <= list[i].endMs + 250) {
        return i;
      }
    }
    return -1;
  });

  // Virtualized window indices (active when > 60 segments for effortless 60fps on long meetups)
  let useVirtualization = $derived(filteredSegments.length > TRANSCRIPT_VIRTUALIZATION_THRESHOLD);
  let transcriptWindow = $derived(getTranscriptWindow(filteredSegments.length, scrollTop, viewportHeight));
  let visibleSegments = $derived(
    filteredSegments.slice(transcriptWindow.startIndex, transcriptWindow.endIndex),
  );

  let previousSegmentCount = 0;
  $effect.pre(() => {
    const count = filteredSegments.length;
    const shrank = count < previousSegmentCount && previousSegmentCount > TRANSCRIPT_VIRTUALIZATION_THRESHOLD;
    previousSegmentCount = count;
    if (!shrank) return;

    untrack(() => {
      const { offset } = getTranscriptWindow(count, scrollTop, viewportHeight);
      if (offset >= scrollTop) return;
      scrollTop = offset;
      if (scrollEl) scrollEl.scrollTop = offset;
    });
  });

  // Gentle auto-scroll to active segment during playback
  let lastAutoScrolledIdx = -1;
  let previousFilter = "";
  $effect.pre(() => {
    const nextFilter = searchScope;
    if (previousFilter === nextFilter) return;
    previousFilter = nextFilter;
    searchSelection = null;
    manualScrollRequest += 1;
    lastAutoScrolledIdx = -1;
    scrollTop = 0;
    if (scrollEl) scrollEl.scrollTop = 0;
  });
  $effect(() => {
    if (
      appStore.rightPaneView !== "transcript" ||
      !appStore.autoScroll ||
      !appStore.isPlaying ||
      activeIndex < 0 ||
      !scrollEl
    ) {
      return;
    }
    if (activeIndex === lastAutoScrolledIdx) return;
    lastAutoScrolledIdx = activeIndex;

    if (!scrollToVisibleSegment(scrollEl, activeIndex) && useVirtualization) {
      scrollEl.scrollTo({ top: approximateSegmentOffset(activeIndex), behavior: "smooth" });
    }
  });

  function scrollToVisibleSegment(container: HTMLDivElement, index: number): boolean {
    const row = container.querySelector<HTMLElement>(`[data-seg-idx="${index}"]`);
    if (!row) return false;
    row.scrollIntoView({ behavior: "smooth", block: "nearest" });
    return true;
  }

  function approximateSegmentOffset(index: number): number {
    return Math.max(0, index * ESTIMATED_TRANSCRIPT_ROW_HEIGHT - viewportHeight / 3);
  }

  async function revealSegment(index: number) {
    const container = scrollEl;
    const segment = filteredSegments[index];
    const scope = searchScope;
    const request = ++manualScrollRequest;
    if (!container || !segment || index < 0) return;

    if (scrollToVisibleSegment(container, index) || !useVirtualization) return;
    container.scrollTop = approximateSegmentOffset(index);
    scrollTop = container.scrollTop;
    await tick();

    if (request === manualScrollRequest && container === scrollEl &&
        scope === searchScope && filteredSegments[index]?.id === segment.id) {
      scrollToVisibleSegment(container, index);
    }
  }

  function stepTranscriptMatch(direction: 1 | -1) {
    const count = filteredSegments.length;
    if (!normalizedSearch || count === 0) return;
    const index = searchIndex < 0
      ? direction === 1 ? 0 : count - 1
      : (searchIndex + direction + count) % count;
    searchSelection = { scope: searchScope, segmentId: filteredSegments[index].id };
    void revealSegment(index);
  }

  function handleScroll(ev: Event) {
    const target = ev.currentTarget as HTMLDivElement;
    scrollTop = target.scrollTop;
    viewportHeight = target.clientHeight;
  }

  function openRename(speakerId: number) {
    const id = appStore.activeProject?.summary.id;
    if (!id) return;
    speakerCorrection = null;
    wordEdit = null;
    speakerRename = { projectId: id, speakerId };
    speakerDraft = appStore.speakerNameMap.get(speakerId) ?? `спикер ${speakerId}`;
  }

  async function saveSpeakerRename() {
    const rename = speakerRename;
    speakerRename = null;
    if (!rename || rename.projectId !== appStore.activeProject?.summary.id) return;
    await appStore.updateSpeakerName(rename.projectId, rename.speakerId, speakerDraft);
  }

  function canCorrectSpeaker(speakerId: number): boolean {
    return !savingCorrection && !appStore.pipeline.active &&
      (appStore.activeProject?.speakers.some((speaker) => speaker.speakerId !== speakerId) ?? false);
  }

  function startSpeakerCorrection(segment: DialogueSegment) {
    if (!projectId || !canCorrectSpeaker(segment.speakerId)) return;
    speakerRename = null;
    wordEdit = null;
    speakerCorrection = { projectId, segmentId: segment.id, from: segment.speakerId };
    replacement = null;
  }

  async function saveSpeakerCorrection(event: SubmitEvent) {
    event.preventDefault();
    const correction = speakerCorrection;
    if (!correction || correction.projectId !== projectId || replacement === null ||
        !canCorrectSpeaker(correction.from)) return;
    savingCorrection = true;
    try {
      const saved = await appStore.reassignSegmentSpeaker(
        correction.projectId, correction.segmentId, correction.from, replacement,
      );
      if (saved && speakerCorrection === correction) speakerCorrection = null;
    } finally {
      savingCorrection = false;
    }
  }

  function startWordEdit(segment: DialogueSegment) {
    if (!projectId || appStore.pipeline.active || savingWord || segment.words.length === 0) return;
    speakerRename = null;
    speakerCorrection = null;
    wordEdit = { projectId, segment };
    chooseWord(0);
  }

  function chooseWord(index: number) {
    editWordIndex = index;
    wordDraft = wordEdit?.segment.words[index]?.text ?? "";
  }

  function suggestWordForVocabulary() {
    const edit = wordEdit;
    const original = edit?.segment.words[editWordIndex]?.text;
    if (!edit || edit.projectId !== projectId || !original || !validWordDraft) return;
    const suggestion = makeVocabularySuggestion(wordDraft, original);
    if (!suggestion) {
      appStore.showToast("этот символ нельзя использовать в черновике словаря", "info");
      return;
    }
    appStore.vocabSuggestion = suggestion;
    appStore.vocabOpen = true;
  }

  async function saveWord(event: SubmitEvent) {
    event.preventDefault();
    const edit = wordEdit;
    const word = edit?.segment.words[editWordIndex];
    if (!edit || !word || edit.projectId !== projectId ||
        !validWordDraft || savingWord || appStore.pipeline.active) return;

    savingWord = true;
    try {
      const saved = await appStore.correctTimedWord(edit.projectId, {
        segmentId: edit.segment.id,
        expectedText: edit.segment.text,
        wordIndex: editWordIndex,
        expectedWord: word.text,
        replacement: wordDraft.trim(),
      });
      if (saved && wordEdit === edit) wordEdit = null;
    } finally {
      savingWord = false;
    }
  }

  function speakerLabel(speakerId: number): string {
    return appStore.speakerNameMap.get(speakerId) ?? `спикер ${speakerId}`;
  }

  async function copySegment(segment: DialogueSegment) {
    const quote = formatTranscriptQuote(segment, speakerLabel(segment.speakerId));
    try {
      await navigator.clipboard.writeText(quote);
      appStore.showToast("реплика скопирована", "success");
    } catch {
      appStore.showToast("не удалось скопировать реплику", "error");
    }
  }

  async function copyMatchingSegments() {
    if (!normalizedSearch || filteredSegments.length === 0 || !projectId) return;
    const scope = searchScope;
    const text = formatTranscriptQuotes(filteredSegments, speakerLabel);
    try {
      await navigator.clipboard.writeText(text);
      if (searchScope === scope) appStore.showToast("найденные реплики скопированы", "success");
    } catch {
      if (searchScope === scope) appStore.showToast("не удалось скопировать найденные реплики", "error");
    }
  }

  function speakerOptionLabel(id: number): string {
    const label = speakerLabel(id);
    return speakerIds.some((other) => other !== id && speakerLabel(other) === label)
      ? `${label} · ${id}`
      : label;
  }

  function matchesSearch(wordText: string): boolean {
    const q = appStore.searchQuery.trim().toLowerCase();
    return q.length > 0 && wordText.toLowerCase().includes(q);
  }
</script>

<section class="glass-panel rounded-[24px] flex flex-col min-h-0 min-w-0 overflow-hidden">
  <!-- Top Studio Header: View Switcher (`расшифровка` | `саммари ии`), pass badge, contextual tools -->
  <div class="flex flex-wrap items-center justify-between gap-2.5 px-4 py-3 border-b border-white/[0.07] shrink-0">
    <div class="flex items-center gap-2.5 shrink-0">
      <!-- Segmented Frosted View Switcher -->
      <div
        role="tablist"
        aria-label="режим панели"
        class="glass-segment rounded-full p-1 flex items-center gap-0.5"
      >
        <button
          type="button"
          role="tab"
          aria-selected={appStore.rightPaneView === "transcript"}
          onclick={() => (appStore.rightPaneView = "transcript")}
          class={`rounded-full px-3.5 py-1 text-[12.5px] calm-transition cursor-pointer ${
            appStore.rightPaneView === "transcript"
              ? "bg-[#A8C7FA]/18 text-[#A8C7FA] font-medium shadow-[inset_0_1px_0_rgba(255,255,255,0.14)]"
              : "text-[#9AA0A6] hover:text-[#E8EAED]"
          }`}
        >
          расшифровка
        </button>

        <button
          type="button"
          role="tab"
          aria-selected={appStore.rightPaneView === "summary"}
          onclick={() => (appStore.rightPaneView = "summary")}
          class={`rounded-full px-3.5 py-1 text-[12.5px] calm-transition cursor-pointer flex items-center gap-1.5 ${
            appStore.rightPaneView === "summary"
              ? "bg-[#A8C7FA]/18 text-[#A8C7FA] font-medium shadow-[inset_0_1px_0_rgba(255,255,255,0.14)]"
              : "text-[#9AA0A6] hover:text-[#E8EAED]"
          }`}
        >
          <span>саммари ии</span>
          {#if appStore.summaryStreaming}
            <span class="calm-pulse h-1.5 w-1.5 rounded-full bg-[#A8C7FA]"></span>
          {:else if appStore.activeProject?.aiSummary}
            <span class="h-1.5 w-1.5 rounded-full bg-[#81C995]"></span>
          {/if}
        </button>
      </div>

      <!-- Completed STT passes badge -->
      {#if appStore.completedPassCount > 0}
        <span
          class={`font-mono-tabular text-[11px] rounded-full px-2.5 py-1 border whitespace-nowrap ${
            appStore.completedPassCount > 1
              ? "bg-[#A8C7FA]/12 border-[#A8C7FA]/28 text-[#A8C7FA]"
              : "bg-white/[0.05] border-white/[0.09] text-[#9AA0A6]"
          }`}
          title="число выполненных прогонов распознавания"
        >
          прогонов: {appStore.completedPassCount}
        </span>
      {/if}
    </div>

    <!-- Contextual right controls -->
    {#if appStore.rightPaneView === "transcript"}
      <div class="flex flex-wrap items-center gap-2 flex-1 justify-end min-w-[220px]">
        <div class="relative flex-1 max-w-[260px] min-w-[130px]">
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
            bind:value={appStore.searchQuery}
            aria-label="поиск по расшифровке"
            onkeydown={(event) => {
              if (event.key === "Enter" && !event.isComposing && !event.altKey && !event.ctrlKey && !event.metaKey) {
                event.preventDefault();
                stepTranscriptMatch(event.shiftKey ? -1 : 1);
              }
            }}
            placeholder="поиск по расшифровке"
            class="glass-input w-full rounded-full pl-8 pr-7 py-1.5 text-[12.5px] placeholder:text-[#9AA0A6]/70"
          />
          {#if appStore.searchQuery}
            <button
              type="button"
              onclick={() => (appStore.searchQuery = "")}
              aria-label="очистить поиск"
              class="absolute right-2 top-1/2 -translate-y-1/2 h-5 w-5 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] cursor-pointer"
            >
              <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
                <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke-linecap="round" />
              </svg>
            </button>
          {/if}
        </div>

        {#if speakerIds.length > 1}
          <select
            value={selectedSpeakerId ?? ""}
            onchange={(event) => selectSpeaker(event.currentTarget.value)}
            aria-label="фильтр по спикеру"
            class="glass-input max-w-[152px] rounded-full px-2.5 py-1.5 text-[12px] cursor-pointer"
          >
            <option value="">все спикеры</option>
            {#each speakerIds as id (id)}
              <option value={id}>{speakerOptionLabel(id)}</option>
            {/each}
          </select>
        {/if}

        {#if hasSegments}
          <button
            type="button"
            onclick={() => (overviewProject = showingOverview ? null : projectId ?? null)}
            aria-expanded={showingOverview}
            aria-controls={showingOverview ? "speaker-coverage" : undefined}
            class="glass-chip rounded-full px-3 py-1.5 text-[12px] whitespace-nowrap cursor-pointer"
          >время речи</button>
        {/if}

        <button
          type="button"
          onclick={() => revealSegment(activeIndex)}
          disabled={activeIndex < 0}
          title={activeIndex >= 0 ? "показать реплику на текущем таймкоде" : "на этом таймкоде нет видимой реплики"}
          class="glass-chip rounded-full px-3 py-1.5 text-[12px] whitespace-nowrap cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
        >к текущей реплике</button>

        <button
          type="button"
          onclick={() => (appStore.autoScroll = !appStore.autoScroll)}
          class={`rounded-full px-3 py-1.5 text-[12px] border calm-transition cursor-pointer whitespace-nowrap ${
            appStore.autoScroll
              ? "bg-[#A8C7FA]/14 border-[#A8C7FA]/32 text-[#A8C7FA]"
              : "bg-white/[0.04] border-white/[0.09] text-[#9AA0A6] hover:text-[#E8EAED]"
          }`}
        >
          автоскролл
        </button>

        <ExportMenu speakerId={selectedSpeakerId} />
      </div>
    {:else}
      <div class="flex items-center gap-2">
        <button
          type="button"
          onclick={() => appStore.openSettings("ai")}
          class="glass-chip rounded-full px-3 py-1.5 text-[12px] text-[#E8EAED]/90 cursor-pointer flex items-center gap-1.5"
        >
          <svg class="h-3.5 w-3.5 text-[#9AA0A6]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
            <circle cx="8" cy="8" r="2.2" />
            <path d="M8 2.2v1.3M8 12.5v1.3M2.2 8h1.3M12.5 8h1.3" stroke-linecap="round" />
          </svg>
          <span>настройки ии</span>
        </button>
      </div>
    {/if}
  </div>

  {#if appStore.rightPaneView === "summary"}
    <SummaryPane />
  {:else}
    <!-- Post-Transcription Action Bar: Additional Passes + Quick AI Summary Trigger -->
    {#if hasSegments}
      <div class="px-4 py-2.5 border-b border-white/[0.07] bg-white/[0.018] flex flex-wrap items-center justify-between gap-2.5 shrink-0">
        <div class="flex flex-wrap items-center gap-2.5">
          <label class="inline-flex items-center gap-2 cursor-pointer">
            <button
              type="button"
              role="switch"
              aria-checked={appStore.extraPassesEnabled}
              aria-label="дополнительные прогоны для точности"
              onclick={() => (appStore.extraPassesEnabled = !appStore.extraPassesEnabled)}
              class="pixel-switch"
            >
              <span class="pixel-switch-thumb"></span>
            </button>
            <span class="text-[12px] text-[#E8EAED]/90">дополнительные прогоны для точности</span>
          </label>

          {#if appStore.extraPassesEnabled || hasExtraPasses}
            <div class="glass-segment rounded-full inline-flex items-center p-0.5">
              <button
                type="button"
                disabled={!canRunPasses || appStore.extraPassCount <= 1}
                onclick={() => appStore.setExtraPassCount(appStore.extraPassCount - 1)}
                aria-label="уменьшить число прогонов"
                class="h-6 w-6 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08] disabled:opacity-30 calm-transition cursor-pointer"
              >
                <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
                  <path d="M4 8h8" stroke-linecap="round" />
                </svg>
              </button>
              <span class="font-mono-tabular text-[11.5px] text-[#E8EAED] px-2 whitespace-nowrap">
                +{pluralizePasses(appStore.extraPassCount)}
              </span>
              <button
                type="button"
                disabled={!canRunPasses || appStore.extraPassCount >= 5}
                onclick={() => appStore.setExtraPassCount(appStore.extraPassCount + 1)}
                aria-label="увеличить число прогонов"
                class="h-6 w-6 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08] disabled:opacity-30 calm-transition cursor-pointer"
              >
                <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
                  <path d="M8 4v8M4 8h8" stroke-linecap="round" />
                </svg>
              </button>
            </div>

            <PassModelSelectors disabled={!canRunPasses} />
            <button
              type="button"
              disabled={!canRunPasses}
              onclick={() => appStore.startAdditionalPasses()}
              class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] font-medium disabled:opacity-40 cursor-pointer"
            >
              запустить доп. прогоны
            </button>

            {#if hasExtraPasses}
              <button
                type="button"
                onclick={() => appStore.exportMultipassFile()}
                title="сохранить объединённый файл всех прогонов (.multipass.md)"
                class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED]/90 cursor-pointer flex items-center gap-1.5"
              >
                <svg class="h-3.5 w-3.5 text-[#81C995]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                  <path d="M8 2.5v7.5m0 0l-2.6-2.6M8 10l2.6-2.6" stroke-linecap="round" stroke-linejoin="round" />
                  <path d="M3 12v1a1 1 0 001 1h8a1 1 0 001-1v-1" stroke-linecap="round" />
                </svg>
                <span>сохранить общий файл прогонов</span>
              </button>
            {/if}
          {/if}
        </div>

        <div class="flex items-center gap-2 ml-auto">
          {#if appStore.summaryStreaming}
            <button
              type="button"
              onclick={() => (appStore.rightPaneView = "summary")}
              class="glass-btn-tonal rounded-full px-3.5 py-1 text-[12px] cursor-pointer flex items-center gap-1.5"
            >
              <span class="calm-pulse h-1.5 w-1.5 rounded-full bg-[#A8C7FA]"></span>
              <span>открыть саммари</span>
            </button>
          {:else}
            <button
              type="button"
              onclick={() => {
                appStore.rightPaneView = "summary";
                if (appStore.isAiConfigured && !appStore.activeProject?.aiSummary) {
                  void appStore.startSummarization();
                }
              }}
              class="glass-btn-primary rounded-full px-3.5 py-1 text-[12px] font-medium cursor-pointer flex items-center gap-1.5"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
                <path d="M8 2.2l1.3 3.9 3.9 1.3-3.9 1.3L8 12.6l-1.3-3.9-3.9-1.3 3.9-1.3L8 2.2z" stroke-linejoin="round" />
              </svg>
              <span>{appStore.activeProject?.aiSummary ? "открыть саммари" : "сделать саммари"}</span>
            </button>
          {/if}
        </div>
      </div>
    {/if}

    {#if showingOverview}
      <section id="speaker-coverage" aria-label="примерное время речи" class="shrink-0 border-b border-white/[0.07] px-4 py-2">
        <p class="mb-1.5 text-[11px] text-[#9AA0A6]">примерное время речи по расшифровке</p>
        {#if speakerCoverage.length > 0}
          <ul class="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto">
            {#each speakerCoverage as speaker (speaker.speakerId)}
              <li>
                <button
                  type="button"
                  onclick={() => selectSpeaker(selectedSpeakerId === speaker.speakerId ? "" : String(speaker.speakerId))}
                  aria-pressed={selectedSpeakerId === speaker.speakerId}
                  disabled={speakerIds.length < 2}
                  class="glass-chip rounded-full px-2.5 py-1 text-[12px] aria-pressed:bg-[#A8C7FA]/15 aria-pressed:text-[#A8C7FA] cursor-pointer disabled:cursor-default"
                >
                  {speakerOptionLabel(speaker.speakerId)}
                  <span class="ml-1 font-mono-tabular text-[#9AA0A6]">{speaker.speechMs < 1000 ? "< 0:01" : formatTimestamp(speaker.speechMs)}</span>
                </button>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="text-[12px] text-[#9AA0A6]">пока нет данных о времени речи</p>
        {/if}
      </section>
    {/if}

    {#if appStore.activeProject}
      {#key appStore.activeProject.summary.id}
        <BookmarksBar
          projectId={appStore.activeProject.summary.id}
          utteranceStartMs={activeIndex < 0 ? null : filteredSegments[activeIndex]?.startMs ?? null}
        />
      {/key}
    {/if}

    {#if wordEdit && wordEdit.projectId === projectId}
      <form onsubmit={saveWord} class="shrink-0 flex flex-wrap items-center gap-2 border-b border-white/[0.08] px-4 py-2">
        <select
          value={editWordIndex}
          onchange={(event) => chooseWord(Number(event.currentTarget.value))}
          disabled={savingWord || appStore.pipeline.active}
          aria-label="слово для исправления"
          class="glass-input max-w-40 rounded-full px-3 py-1 text-[12px]"
        >
          {#each wordEdit.segment.words as word, index (index)}
            <option value={index}>{index + 1} · {word.text}</option>
          {/each}
        </select>
        <input
          type="text"
          bind:value={wordDraft}
          aria-label="исправленное слово"
          aria-invalid={!validWordDraft}
          disabled={savingWord || appStore.pipeline.active}
          maxlength="160"
          class="glass-input min-w-32 flex-1 rounded-full px-3 py-1 text-[12px]"
        />
        <button type="submit" disabled={!validWordDraft || savingWord || appStore.pipeline.active} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] disabled:opacity-40">сохранить</button>
        <button type="button" onclick={suggestWordForVocabulary} disabled={!validWordDraft || savingWord} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] disabled:opacity-40">предложить для словаря</button>
        <button type="button" onclick={() => (wordEdit = null)} class="px-2 py-1 text-[12px] text-[#9AA0A6]">закрыть</button>
        <p class="basis-full text-[11px] text-[#9AA0A6]">одно слово без пробелов, таймкод и спикер сохраняются</p>
      </form>
    {/if}

    {#if speakerCorrection && speakerCorrection.projectId === projectId}
      <form onsubmit={saveSpeakerCorrection} class="shrink-0 flex flex-wrap items-center gap-2 border-b border-white/[0.08] px-4 py-2">
        <label for="replacement-speaker" class="text-[12px] text-[#9AA0A6]">
          спикер выбранной реплики
        </label>
        <select
          id="replacement-speaker"
          bind:value={replacement}
          disabled={savingCorrection || appStore.pipeline.active}
          class="glass-input rounded-full px-3 py-1 text-[12px]"
        >
          <option value={null}>выберите спикера</option>
          {#each replacementOptions as speaker (speaker.speakerId)}
            <option value={speaker.speakerId}>{speakerOptionLabel(speaker.speakerId)}</option>
          {/each}
        </select>
        <button type="submit" disabled={savingCorrection || replacement === null || appStore.pipeline.active} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] disabled:opacity-40">
          сохранить
        </button>
        <button type="button" onclick={() => (speakerCorrection = null)} class="px-2 py-1 text-[12px] text-[#9AA0A6]">закрыть</button>
        <p class="basis-full text-[11px] text-[#9AA0A6]">только текущая расшифровка, сохранённое саммари и прогоны не меняются</p>
      </form>
    {/if}

    <!-- Inline speaker rename floating bar when renaming a speaker -->
    {#if renamingSpeakerId !== null}
      <div class="px-5 py-2.5 bg-white/[0.045] border-b border-white/[0.08] flex items-center gap-2.5 shrink-0">
        <span class="text-[12px] text-[#9AA0A6] shrink-0">
          имя для спикера {renamingSpeakerId}
        </span>
        <input
          type="text"
          bind:value={speakerDraft}
          placeholder="например, Алексей"
          onkeydown={(e) => {
            if (e.key === "Enter") void saveSpeakerRename();
            if (e.key === "Escape") speakerRename = null;
          }}
          class="glass-input flex-1 rounded-full px-3.5 py-1 text-[13px]"
        />
        <button
          type="button"
          onclick={saveSpeakerRename}
          class="glass-btn-primary rounded-full px-3.5 py-1 text-[12px] font-medium cursor-pointer"
        >
          сохранить
        </button>
        <button
          type="button"
          onclick={() => (speakerRename = null)}
          class="text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] px-2 cursor-pointer"
        >
          отмена
        </button>
      </div>
    {/if}

    {#if normalizedSearch}
      <div role="group" aria-label="совпадения в расшифровке" class="shrink-0 flex items-center justify-between gap-2 border-b border-white/[0.07] px-4 py-1.5">
        <span role="status" class="text-[11px] text-[#9AA0A6]">
          {filteredSegments.length === 0 ? "не найдено" : searchIndex < 0 ? `найдено: ${filteredSegments.length}` : `${searchIndex + 1} из ${filteredSegments.length}`}
        </span>
        <div class="flex flex-wrap items-center justify-end gap-1">
          <button
            type="button"
            onclick={copyMatchingSegments}
            disabled={filteredSegments.length === 0}
            class="glass-chip rounded-full px-2.5 py-0.5 text-[11px] disabled:opacity-40"
          >копировать найденные реплики</button>
          <button type="button" aria-label="предыдущее совпадение" onclick={() => stepTranscriptMatch(-1)} disabled={filteredSegments.length === 0} class="glass-chip rounded-full px-2 py-0.5 text-[12px] disabled:opacity-40">‹</button>
          <button type="button" aria-label="следующее совпадение" onclick={() => stepTranscriptMatch(1)} disabled={filteredSegments.length === 0} class="glass-chip rounded-full px-2 py-0.5 text-[12px] disabled:opacity-40">›</button>
        </div>
      </div>
    {/if}

    <!-- Virtualized dialogue stream with generous bottom padding so StatusPill never overlaps the last row -->
    <div
      bind:this={scrollEl}
      onscroll={handleScroll}
      class="flex-1 overflow-y-auto px-5 pt-4 pb-28"
    >
      {#if filteredSegments.length === 0}
        <div class="h-full min-h-[260px] flex flex-col items-center justify-center text-center py-12 px-6">
          {#if appStore.pipeline.active}
            <p class="font-display text-[15px] text-[#E8EAED]">подготавливаем первые реплики</p>
            <p class="text-[13px] text-[#9AA0A6] mt-1.5 max-w-[40ch] leading-relaxed">
              сегменты появятся здесь по мере обработки — можно уже смотреть видео слева
            </p>
          {:else if normalizedSearch || selectedSpeakerId !== null}
            <p class="font-display text-[15px] text-[#E8EAED]">совпадений не найдено</p>
            <p class="text-[13px] text-[#9AA0A6] mt-1">
              измените запрос или выберите другого спикера
            </p>
          {:else}
            <p class="text-[14px] text-[#9AA0A6]">расшифровка пока пуста</p>
          {/if}
        </div>
      {:else}
        <div
          style="padding-top: {transcriptWindow.topSpacerPx}px; padding-bottom: {transcriptWindow.bottomSpacerPx}px;"
          class="flex flex-col gap-2"
        >
          {#each visibleSegments as seg, offset (seg.id)}
            {@const globalIdx = transcriptWindow.startIndex + offset}
            {@const isActive = globalIdx === activeIndex}
            {@const theme = speakerTheme(seg.speakerId)}
            <article
              data-seg-idx={globalIdx}
              class:transcript-search-hit={searchIndex === globalIdx}
              class={`relative rounded-[18px] px-4 py-3.5 border calm-transition ${
                isActive
                  ? "bg-[#A8C7FA]/[0.085] border-[#A8C7FA]/30 shadow-[inset_0_1px_0_rgba(255,255,255,0.1)]"
                  : "bg-white/[0.025] border-white/[0.06] hover:bg-white/[0.04]"
              }`}
            >
              <!-- Speaker pill, clickable timestamp and transcript actions -->
              <div class="flex items-center justify-between gap-2 mb-2">
                <button
                  type="button"
                  onclick={() => openRename(seg.speakerId)}
                  title="нажмите, чтобы переименовать спикера"
                  class="rounded-full px-2.5 py-0.5 text-[12px] font-medium flex items-center gap-1.5 hover:brightness-110 calm-transition cursor-pointer"
                  style="background: {theme.bg}; border: 1px solid {theme.border}; color: {theme.text};"
                >
                  <span class="h-1.5 w-1.5 rounded-full" style="background: {theme.dot};"></span>
                  <span>{speakerLabel(seg.speakerId)}</span>
                </button>

                <div class="flex shrink-0 items-center gap-1">
                  <button
                    type="button"
                    onclick={() => appStore.seekFromReference(seg.startMs)}
                    title="перейти к моменту в видео"
                    class="font-mono-tabular text-[11.5px] text-[#9AA0A6] hover:text-[#A8C7FA] px-2 py-0.5 rounded-full hover:bg-white/[0.06] calm-transition cursor-pointer"
                  >
                    {formatTimestamp(seg.startMs)}
                  </button>
                  <button
                    type="button"
                    onclick={() => startSpeakerCorrection(seg)}
                    disabled={!canCorrectSpeaker(seg.speakerId)}
                    title="сменить спикера этой реплики"
                    aria-label="сменить спикера этой реплики"
                    class="flex h-7 w-7 items-center justify-center rounded-full text-[#9AA0A6] hover:text-[#A8C7FA] hover:bg-white/[0.06] disabled:opacity-35 calm-transition cursor-pointer"
                  >
                    <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                      <path d="M2.5 5.25h10.75m0 0-2-2m2 2-2 2m2.25 3.5H2.75m0 0 2-2m-2 2 2 2" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    onclick={() => appStore.toggleSegmentLoop(seg)}
                    disabled={seg.endMs <= seg.startMs}
                    title="повторять реплику"
                    aria-label="повторять реплику"
                    aria-pressed={appStore.segmentLoop?.projectId === projectId && appStore.segmentLoop?.segmentId === seg.id}
                    class="flex h-7 w-7 items-center justify-center rounded-full text-[#9AA0A6] hover:text-[#A8C7FA] hover:bg-white/[0.06] aria-pressed:text-[#A8C7FA] aria-pressed:bg-[#A8C7FA]/15 disabled:opacity-40 calm-transition cursor-pointer"
                  >
                    <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                      <path d="M4.25 4.5h5.5a3 3 0 0 1 3 3v1M4.25 4.5l2-2m-2 2 2 2M11.75 11.5h-5.5a3 3 0 0 1-3-3v-1m8.5 4-2-2m2 2-2 2" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    onclick={() => startWordEdit(seg)}
                    disabled={seg.words.length === 0 || savingWord || appStore.pipeline.active}
                    title="исправить слово"
                    aria-label="исправить слово"
                    class="flex h-7 w-7 items-center justify-center rounded-full text-[#9AA0A6] hover:text-[#A8C7FA] hover:bg-white/[0.06] disabled:opacity-35 calm-transition cursor-pointer"
                  >
                    <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                      <path d="m3 10.75-0.5 2.75 2.75-0.5L13 5.25a1.6 1.6 0 0 0-2.25-2.25L3 10.75Zm6.5-6.5 2.25 2.25" />
                    </svg>
                  </button>
                  <button
                    type="button"
                    onclick={() => copySegment(seg)}
                    title="копировать реплику с таймкодом"
                    aria-label="копировать реплику с таймкодом"
                    class="flex h-7 w-7 items-center justify-center rounded-full text-[#9AA0A6] hover:text-[#A8C7FA] hover:bg-white/[0.06] calm-transition cursor-pointer"
                  >
                    <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true">
                      <rect x="5.25" y="5.25" width="8.5" height="8.5" rx="1.5" />
                      <path d="M10.75 5.25V3.75a1.5 1.5 0 0 0-1.5-1.5h-5.5a1.5 1.5 0 0 0-1.5 1.5v5.5a1.5 1.5 0 0 0 1.5 1.5h1.5" />
                    </svg>
                  </button>
                </div>
              </div>

              <!-- Natural-cased transcript text with clickable word-level timestamps -->
              <p class="transcript-selectable text-[15.5px] leading-[1.7] text-[#E8EAED]/95 max-w-[68ch]">
                {#if seg.words.length > 0}
                  {#each seg.words as word, wIdx (wIdx)}
                    {@const wordActive =
                      isActive &&
                      appStore.currentTimeMs >= word.startMs &&
                      appStore.currentTimeMs <= word.endMs + 120}
                    <button
                      type="button"
                      onclick={() => appStore.requestSeek(word.startMs)}
                      class={`inline text-left rounded px-0.5 -mx-0.5 hover:bg-white/10 calm-transition cursor-pointer ${
                        wordActive ? "text-[#A8C7FA]" : ""
                      } ${matchesSearch(word.text) ? "bg-[#FDD663]/22" : ""}`}
                    >{word.text}</button>{#if wIdx < seg.words.length - 1}{" "}{/if}
                  {/each}
                {:else}
                  {seg.text}
                {/if}
              </p>
            </article>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
</section>

<style>
  .transcript-search-hit {
    outline: 2px solid #FDD663;
    outline-offset: -2px;
  }
</style>
