<script lang="ts">
  import PassModelSelectors from "./PassModelSelectors.svelte";
  import { formatRelativeDate, pluralizePasses, pluralizeTerms } from "../format";
  import { findSummaryMatches, getMarkdownHeadings, getMarkdownSection, getSummaryChecklist, parseMarkdownBlocks, toggleSavedSummaryTask, type InlineToken, type SummaryTask } from "../markdown";
  import { appStore } from "../state.svelte";
  import type { SummaryExportFormat } from "../types";

  let copied = $state(false);
  let exportingSummary = $state(false);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;
  let scrollEl = $state<HTMLDivElement | null>(null);
  let outlineOpen = $state(false);
  let searchOpen = $state(false);
  let searchQuery = $state("");
  let matchIndex = $state(-1);
  let summaryEditor = $state.raw<{ projectId: string; expected: string } | null>(null);
  let summaryDraft = $state("");
  let savingSummaryEdit = $state(false);
  let savingTask = $state(false);

  let activeProject = $derived(appStore.activeProject);
  let hasSegments = $derived((activeProject?.segments.length ?? 0) > 0);
  let extraPasses = $derived(activeProject?.passes ?? []);
  let hasExtraPasses = $derived(extraPasses.length > 0);

  let isStreamingThisProject = $derived(
    appStore.summaryStreaming &&
      appStore.summaryStreamingProjectId === activeProject?.summary.id,
  );

  let displayMarkdown = $derived.by(() => {
    if (isStreamingThisProject) return appStore.summaryStreamText;
    return activeProject?.aiSummary?.contentMd ?? "";
  });

  let blocks = $derived(activeProject?.summary.id && displayMarkdown ? parseMarkdownBlocks(displayMarkdown) : []);
  let summaryError = $derived(
    appStore.summaryFailure?.projectId === activeProject?.summary.id ? appStore.summaryFailure?.message : undefined,
  );
  let savedMarkdown = $derived(isStreamingThisProject ? null : activeProject?.aiSummary?.contentMd ?? null);
  let editingSavedSummary = $derived(
    summaryEditor !== null && summaryEditor.projectId === activeProject?.summary.id && !isStreamingThisProject,
  );

  $effect.pre(() => {
    if (summaryEditor && !editingSavedSummary) summaryEditor = null;
  });

  function startSummaryEdit() {
    const id = activeProject?.summary.id;
    if (!id || !savedMarkdown || savingSummaryEdit || savingTask) return;
    summaryDraft = savedMarkdown;
    summaryEditor = { projectId: id, expected: savedMarkdown };
  }

  async function changeSummaryTask(task: SummaryTask) {
    const id = activeProject?.summary.id;
    const source = savedMarkdown;
    if (!id || !source || editingSavedSummary || savingSummaryEdit || savingTask) return;
    if (!blocks.some((block) => block.kind === "list" && block.tasks?.includes(task))) return;
    const updated = toggleSavedSummaryTask(source, task);
    if (!updated) return;
    savingTask = true;
    try {
      await appStore.editSavedSummary(id, source, updated);
    } finally {
      savingTask = false;
    }
  }

  async function saveSummaryEdit(event: SubmitEvent) {
    event.preventDefault();
    const editor = summaryEditor;
    const draft = summaryDraft;
    if (!editor || !editingSavedSummary || savingSummaryEdit || !draft.trim() || draft === editor.expected) return;
    savingSummaryEdit = true;
    try {
      const saved = await appStore.editSavedSummary(editor.projectId, editor.expected, draft);
      if (saved && summaryEditor === editor) summaryEditor = null;
    } finally {
      savingSummaryEdit = false;
    }
  }
  let outline = $derived(savedMarkdown ? getMarkdownHeadings(blocks) : []);
  let checklist = $derived(savedMarkdown ? getSummaryChecklist(savedMarkdown, blocks) : null);
  let outlineSource = $derived(JSON.stringify([activeProject?.summary.id, savedMarkdown]));
  let searchMatches = $derived(searchOpen && savedMarkdown ? findSummaryMatches(blocks, searchQuery) : []);
  let activeMatch = $derived(searchMatches[matchIndex]);

  $effect(() => {
    if (outlineSource) {
      outlineOpen = false;
      searchOpen = false;
      searchQuery = "";
      matchIndex = -1;
    }
  });

  async function copyRemainingTasks() {
    const snapshot = checklist;
    const source = outlineSource;
    if (!savedMarkdown || !snapshot?.remaining) return;
    try {
      await navigator.clipboard.writeText(snapshot.markdown);
      if (outlineSource === source) appStore.showToast("открытые задачи скопированы", "success");
    } catch {
      if (outlineSource === source) appStore.showToast("не удалось скопировать задачи", "error");
    }
  }

  async function copySection(index: number) {
    if (!savedMarkdown) return;
    const source = outlineSource;
    const text = getMarkdownSection(savedMarkdown, blocks, index);
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      if (outlineSource === source) appStore.showToast("раздел саммари скопирован", "success");
    } catch {
      if (outlineSource === source) appStore.showToast("не удалось скопировать раздел", "error");
    }
  }

  function navigateToHeading(index: number) {
    if (!scrollEl || !savedMarkdown) return;
    const heading = scrollEl.querySelector<HTMLElement>(`[data-summary-heading="${index}"]`);
    if (!heading) return;
    heading.focus({ preventScroll: true });
    scrollToSummaryBlock(heading);
  }

  function scrollToSummaryBlock(block: HTMLElement) {
    if (!scrollEl) return;
    const offset = block.getBoundingClientRect().top - scrollEl.getBoundingClientRect().top;
    scrollEl.scrollTo({ top: scrollEl.scrollTop + offset - 12, behavior: "smooth" });
  }

  function stepSummaryMatch(direction: 1 | -1) {
    if (!scrollEl || searchMatches.length === 0) return;
    const count = searchMatches.length;
    matchIndex = matchIndex < 0
      ? direction === 1 ? 0 : count - 1
      : (matchIndex + direction + count) % count;
    const block = scrollEl.querySelector<HTMLElement>(`[data-summary-block="${searchMatches[matchIndex]}"]`);
    if (block) scrollToSummaryBlock(block);
  }

  let activeModelLabel = $derived(
    (isStreamingThisProject
      ? appStore.summaryStreamModel
      : activeProject?.aiSummary?.modelName) || appStore.aiSettings.modelName.trim(),
  );

  let canRunPasses = $derived(hasSegments && !appStore.pipeline.active);
  let waitingForTranscript = $derived(
    appStore.pipeline.active && (appStore.pipeline.mode === "transcribe" || appStore.summaryIncludeExtraPasses) &&
    appStore.pipeline.projectId === activeProject?.summary.id,
  );
  let canSummarize = $derived(hasSegments && !waitingForTranscript && !appStore.summaryStreaming && !editingSavedSummary && !savingSummaryEdit && !savingTask);

  // Gently keep viewport pinned near bottom while streaming tokens if user hasn't scrolled far up
  $effect(() => {
    const _len = appStore.summaryStreamText.length;
    if (!isStreamingThisProject || !scrollEl || _len === 0) return;
    const distanceFromBottom = scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight;
    if (distanceFromBottom < 140) {
      scrollEl.scrollTop = scrollEl.scrollHeight;
    }
  });

  async function exportSavedSummary(format: SummaryExportFormat) {
    if (!savedMarkdown || exportingSummary) return;
    exportingSummary = true;
    try {
      await appStore.exportProjectSummary(format);
    } finally {
      exportingSummary = false;
    }
  }

  async function copySummary() {
    if (!displayMarkdown) return;
    try {
      await navigator.clipboard.writeText(displayMarkdown);
      copied = true;
      if (copyTimer) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copied = false;
      }, 2000);
      appStore.showToast("саммари скопировано", "success");
    } catch {
      appStore.showToast("не удалось скопировать в буфер", "error");
    }
  }
</script>

{#snippet renderTokens(tokens: InlineToken[])}
  {#each tokens as tok, idx (idx)}
    {#if tok.kind === "timestamp"}
      <button
        type="button"
        onclick={() => appStore.seekFromReference(tok.ms)}
        title="перейти к моменту в видео"
        class="inline-flex items-center align-baseline font-mono-tabular text-[11.5px] leading-none rounded-full bg-[#A8C7FA]/12 border border-[#A8C7FA]/28 text-[#A8C7FA] hover:bg-[#A8C7FA]/24 hover:border-[#A8C7FA]/45 px-2 py-0.5 mx-0.5 calm-transition cursor-pointer"
      >
        {tok.label}
      </button>
    {:else if tok.kind === "bold"}
      <strong class="font-semibold text-[#F1F3F4]">{tok.text}</strong>
    {:else if tok.kind === "italic"}
      <em class="italic text-[#D8DCE2]">{tok.text}</em>
    {:else if tok.kind === "code"}
      <code class="font-mono-tabular text-[13px] rounded-[6px] bg-white/[0.08] border border-white/[0.09] px-1.5 py-0.5 text-[#E8EAED]">
        {tok.text}
      </code>
    {:else}
      {tok.text}
    {/if}
  {/each}
{/snippet}

<div class="flex flex-1 flex-col min-h-0 overflow-hidden">
  <!-- Cohesive post-transcription & AI summary control deck (flat hairlines, zero nested boxes) -->
  <div class="px-5 py-3.5 border-b border-white/[0.07] bg-white/[0.018] flex flex-col gap-3 shrink-0">
    <!-- Row 1: Additional STT Passes -->
    <div class="flex flex-wrap items-center justify-between gap-2.5">
      <div class="flex flex-wrap items-center gap-3">
        <label class="inline-flex items-center gap-2.5 cursor-pointer">
          <button
            type="button"
            role="switch"
            aria-checked={appStore.extraPassesEnabled}
            aria-label="дополнительные прогоны для точности"
            disabled={!hasSegments}
            onclick={() => (appStore.extraPassesEnabled = !appStore.extraPassesEnabled)}
            class="pixel-switch"
          >
            <span class="pixel-switch-thumb"></span>
          </button>
          <span class="text-[12.5px] text-[#E8EAED]">дополнительные прогоны для точности</span>
        </label>

        {#if appStore.extraPassesEnabled || hasExtraPasses}
          <div class="flex flex-wrap items-center gap-2">
            <!-- Compact +1 .. +5 stepper -->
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
              class="glass-btn-tonal rounded-full px-3.5 py-1 text-[12px] font-medium disabled:opacity-40 cursor-pointer flex items-center gap-1.5"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                <path d="M3 5.5h8.5m0 0L9 3m2.5 2.5L9 8" stroke-linecap="round" stroke-linejoin="round" />
                <path d="M13 10.5H4.5m0 0L7 8m-2.5 2.5L7 13" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <span>запустить доп. прогоны</span>
            </button>
          </div>
        {/if}
      </div>

      {#if hasExtraPasses}
        <button
          type="button"
          onclick={() => appStore.exportMultipassFile()}
          class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED]/90 cursor-pointer flex items-center gap-1.5"
        >
          <svg class="h-3.5 w-3.5 text-[#81C995]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
            <path d="M8 2.5v7.5m0 0l-2.6-2.6M8 10l2.6-2.6" stroke-linecap="round" stroke-linejoin="round" />
            <path d="M3 12v1a1 1 0 001 1h8a1 1 0 001-1v-1" stroke-linecap="round" />
          </svg>
          <span>сохранить общий файл прогонов</span>
        </button>
      {/if}
    </div>

    <!-- Completed passes quiet strip -->
    {#if hasExtraPasses}
      <div class="flex flex-wrap items-center gap-1.5">
        <span class="rounded-full bg-white/[0.05] border border-white/[0.08] px-2.5 py-0.5 text-[11px] text-[#9AA0A6]">
          прогон 1 · основной
        </span>
        {#each extraPasses as pass (pass.id)}
          <span
            class="rounded-full bg-[#A8C7FA]/[0.09] border border-[#A8C7FA]/22 px-2.5 py-0.5 text-[11px] text-[#A8C7FA]/90"
            title={pass.paramsSummary}
          >
            прогон {pass.passNumber} · {pass.label}
          </span>
        {/each}
      </div>
    {/if}

    <!-- Row 2: Send to AI controls -->
    <div class="pt-3 border-t border-white/[0.06] flex flex-col gap-2.5">
      <div class="flex flex-wrap items-center justify-between gap-x-5 gap-y-2">
        <div class="flex flex-wrap items-center gap-x-5 gap-y-2">
          <!-- Attached meetup vocabulary toggle -->
          <div class="inline-flex items-center gap-2">
            <label class="inline-flex items-center gap-2 cursor-pointer">
              <button
                type="button"
                role="switch"
                aria-checked={appStore.summaryIncludeVocab}
                aria-label="учитывать словарь терминов"
                onclick={() => (appStore.summaryIncludeVocab = !appStore.summaryIncludeVocab)}
                class="pixel-switch"
              >
                <span class="pixel-switch-thumb"></span>
              </button>
              <span class="text-[12.5px] text-[#E8EAED]">учитывать словарь терминов</span>
            </label>
            <button
              type="button"
              onclick={() => (appStore.vocabOpen = true)}
              class="font-mono-tabular text-[11px] rounded-full bg-white/[0.06] border border-white/[0.09] px-2 py-0.5 text-[#9AA0A6] hover:text-[#A8C7FA] hover:border-[#A8C7FA]/35 calm-transition cursor-pointer"
              title="открыть словарь терминов"
            >
              {appStore.activeVocabTermsCount > 0
                ? pluralizeTerms(appStore.activeVocabTermsCount)
                : "пусто"}
            </button>
          </div>

          <!-- Include all passes toggle -->
          <label
            class={`inline-flex items-center gap-2 ${
              hasExtraPasses ? "cursor-pointer" : "cursor-not-allowed"
            }`}
          >
            <button
              type="button"
              role="switch"
              aria-checked={hasExtraPasses && appStore.summaryIncludeExtraPasses}
              aria-label={`использовать все прогоны (${Math.max(1, appStore.completedPassCount)})`}
              disabled={!hasExtraPasses}
              onclick={() =>
                (appStore.summaryIncludeExtraPasses = !appStore.summaryIncludeExtraPasses)}
              class="pixel-switch"
            >
              <span class="pixel-switch-thumb"></span>
            </button>
            <span class={`text-[12.5px] ${hasExtraPasses ? "text-[#E8EAED]" : "text-[#9AA0A6]/70"}`}>
              использовать все прогоны ({Math.max(1, appStore.completedPassCount)})
            </span>
          </label>
        </div>

        <!-- Active AI model selector shortcut -->
        <button
          type="button"
          onclick={() => appStore.openSettings("ai")}
          class="glass-chip rounded-full px-2.5 py-1 text-[11.5px] flex items-center gap-1.5 cursor-pointer max-w-[230px]"
          title="настроить провайдер и модель ии"
        >
          <span
            class="h-1.5 w-1.5 rounded-full shrink-0"
            class:bg-[#81C995]={appStore.isAiConfigured}
            class:bg-[#FDD663]={!appStore.isAiConfigured}
          ></span>
          <span class="font-mono-tabular truncate text-[#E8EAED]/90">
            {appStore.aiSettings.modelName.trim() || "выбрать модель ии"}
          </span>
        </button>
      </div>

      <!-- Optional focus hint + primary action pill -->
      <div class="flex items-center gap-2">
        <div class="relative flex-1 min-w-0">
          <input
            type="text"
            bind:value={appStore.summaryFocusHint}
            disabled={appStore.summaryStreaming}
            placeholder="доп. фокус для саммари (например, риски, архитектура, сроки)"
            onkeydown={(e) => {
              if (e.key === "Enter" && canSummarize) {
                void appStore.startSummarization();
              }
            }}
            class="glass-input w-full rounded-full px-3.5 py-1.5 text-[12.5px] placeholder:text-[#9AA0A6]/70 disabled:opacity-55"
          />
          {#if appStore.summaryFocusHint && !appStore.summaryStreaming}
            <button
              type="button"
              onclick={() => (appStore.summaryFocusHint = "")}
              aria-label="очистить фокус"
              class="absolute right-2.5 top-1/2 -translate-y-1/2 h-5 w-5 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] cursor-pointer"
            >
              <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
                <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke-linecap="round" />
              </svg>
            </button>
          {/if}
        </div>

        {#if isStreamingThisProject}
          <button
            type="button"
            onclick={() => appStore.stopSummarization()}
            class="rounded-full bg-[#F28B82]/15 border border-[#F28B82]/35 px-4 py-1.5 text-[12.5px] font-medium text-[#F28B82] hover:bg-[#F28B82]/25 calm-transition cursor-pointer shrink-0 flex items-center gap-1.5"
          >
            <svg class="h-3 w-3" viewBox="0 0 16 16" fill="currentColor">
              <rect x="3.5" y="3.5" width="9" height="9" rx="1.8" />
            </svg>
            <span>стоп</span>
          </button>
        {:else}
          <button
            type="button"
            disabled={!canSummarize}
            onclick={() => appStore.startSummarization()}
            class="glass-btn-primary rounded-full px-4 py-1.5 text-[12.5px] font-medium disabled:opacity-40 cursor-pointer shrink-0 flex items-center gap-1.5"
          >
            <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
              <path d="M8 2.2l1.3 3.9 3.9 1.3-3.9 1.3L8 12.6l-1.3-3.9-3.9-1.3 3.9-1.3L8 2.2z" stroke-linejoin="round" />
            </svg>
            <span>сделать саммари</span>
          </button>
        {/if}
      </div>
    </div>
  </div>

  <!-- Streaming Markdown Summary Document Area (bottom padding prevents floating StatusPill overlap) -->
  <div bind:this={scrollEl} class="flex-1 overflow-y-auto px-6 pt-5 pb-28">
    {#if summaryError}
      <div class="mb-5 rounded-[18px] bg-[#F28B82]/[0.09] border border-[#F28B82]/28 px-4 py-3.5 flex flex-col gap-2.5">
        <div class="flex items-start gap-2.5">
          <svg
            class="h-4 w-4 text-[#F28B82] shrink-0 mt-0.5"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
          >
            <circle cx="8" cy="8" r="6" />
            <path d="M8 5v3.5M8 10.8h.01" stroke-linecap="round" />
          </svg>
          <p class="text-[13px] text-[#F28B82] leading-relaxed whitespace-normal break-words">
            {summaryError}
          </p>
        </div>
        <div class="flex items-center gap-2 pl-6">
          <button
            type="button"
            onclick={() => appStore.openSettings("ai")}
            class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED] cursor-pointer"
          >
            открыть настройки ии
          </button>
          <button
            type="button"
            onclick={() => appStore.startSummarization()}
            class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer"
          >
            повторить
          </button>
        </div>
      </div>
    {/if}

    {#if displayMarkdown || isStreamingThisProject}
      <!-- Document meta & actions bar -->
      <div class="mb-5 pb-3 border-b border-white/[0.07] flex flex-wrap items-center justify-between gap-2.5">
        <div class="flex flex-wrap items-center gap-2 text-[11.5px] text-[#9AA0A6]">
          {#if isStreamingThisProject}
            <span class="inline-flex items-center gap-1.5 text-[#A8C7FA]">
              <span class="calm-pulse h-2 w-2 rounded-full bg-[#A8C7FA]"></span>
              <span>потоковая генерация</span>
            </span>
          {:else if activeProject?.aiSummary}
            <span class="inline-flex items-center gap-1.5 text-[#81C995]">
              <span class="h-1.5 w-1.5 rounded-full bg-[#81C995]"></span>
              <span>сохранено {formatRelativeDate(activeProject.aiSummary.updatedAt)}</span>
            </span>
          {/if}

          {#if activeModelLabel}
            <span class="font-mono-tabular rounded-full bg-white/[0.06] border border-white/[0.08] px-2.5 py-0.5 text-[11px] text-[#E8EAED]/85">
              {activeModelLabel}
            </span>
          {/if}

          {#if activeProject?.aiSummary?.includeExtraPasses}
            <span class="font-mono-tabular rounded-full bg-[#A8C7FA]/10 border border-[#A8C7FA]/25 px-2.5 py-0.5 text-[11px] text-[#A8C7FA]">
              мультипроход
            </span>
          {/if}
        </div>

        <div class="flex items-center gap-1.5">
          {#if displayMarkdown}
            <button
              type="button"
              onclick={copySummary}
              class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED] cursor-pointer flex items-center gap-1.5"
            >
              {#if copied}
                <svg class="h-3.5 w-3.5 text-[#81C995]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
                  <path d="M3.5 8.5l3 3 6-6.5" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span class="text-[#81C995]">скопировано</span>
              {:else}
                <svg class="h-3.5 w-3.5 text-[#9AA0A6]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                  <rect x="5.5" y="5.5" width="7.5" height="7.5" rx="1.6" />
                  <path d="M10.5 5.5V4a1.5 1.5 0 00-1.5-1.5H4A1.5 1.5 0 002.5 4v5A1.5 1.5 0 004 10.5h1.5" />
                </svg>
                <span>копировать</span>
              {/if}
            </button>
          {/if}

          {#if activeProject?.aiSummary && !isStreamingThisProject}
            <button
              type="button"
              onclick={startSummaryEdit}
              disabled={editingSavedSummary || savingSummaryEdit || savingTask}
              class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED] cursor-pointer disabled:opacity-40"
            >править саммари</button>
            <button
              type="button"
              onclick={() => exportSavedSummary("md")}
              disabled={exportingSummary}
              title="экспорт сохранённого саммари в Markdown"
              class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED] cursor-pointer flex items-center gap-1.5 disabled:opacity-40"
            >
              <svg class="h-3.5 w-3.5 text-[#A8C7FA]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                <path d="M8 2.5v7.5m0 0l-2.6-2.6M8 10l2.6-2.6" stroke-linecap="round" stroke-linejoin="round" />
                <path d="M3 12v1a1 1 0 001 1h8a1 1 0 001-1v-1" stroke-linecap="round" />
              </svg>
              <span>экспорт .md</span>
            </button>
            <button
              type="button"
              onclick={() => exportSavedSummary("txt")}
              disabled={exportingSummary}
              title="экспорт сохранённого саммари обычным текстом"
              class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#E8EAED] cursor-pointer disabled:opacity-40"
            >экспорт .txt</button>
          {/if}

          {#if isStreamingThisProject}
            <button
              type="button"
              onclick={() => appStore.stopSummarization()}
              class="rounded-full bg-[#F28B82]/14 border border-[#F28B82]/30 px-3 py-1 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/24 calm-transition cursor-pointer"
            >
              стоп
            </button>
          {/if}
        </div>
      </div>

      {#if editingSavedSummary}
        <form onsubmit={saveSummaryEdit} class="mb-3 max-w-[68ch] flex flex-col gap-2 rounded-[16px] border border-white/[0.08] p-3">
          <label for="summary-markdown-draft" class="text-[12px] text-[#9AA0A6]">саммари в Markdown</label>
          <textarea
            id="summary-markdown-draft"
            bind:value={summaryDraft}
            disabled={savingSummaryEdit}
            rows="8"
            class="glass-input w-full resize-y rounded-xl p-3 text-[13px]"
          ></textarea>
          <div class="flex flex-wrap gap-2">
            <button type="submit" disabled={savingSummaryEdit || !summaryDraft.trim() || summaryDraft === summaryEditor?.expected} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] disabled:opacity-40">сохранить</button>
            <button type="button" onclick={() => (summaryEditor = null)} disabled={savingSummaryEdit} class="px-2 py-1 text-[12px] text-[#9AA0A6] disabled:opacity-40">отменить</button>
          </div>
        </form>
      {/if}

      {#if checklist?.total}
        <div class="mb-3 max-w-[68ch] flex flex-wrap items-center gap-2 text-[12px] text-[#9AA0A6]">
          <span role="status">осталось задач: {checklist.remaining} из {checklist.total}</span>
          <button
            type="button"
            onclick={copyRemainingTasks}
            disabled={checklist.remaining === 0 || savingTask}
            class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#A8C7FA] cursor-pointer disabled:opacity-40"
          >копировать открытые задачи</button>
        </div>
      {/if}

      {#if outline.length > 0}
        <div class="mb-3 max-w-[68ch]">
          <button
            type="button"
            onclick={() => (outlineOpen = !outlineOpen)}
            aria-expanded={outlineOpen}
            aria-controls={outlineOpen ? "summary-outline" : undefined}
            class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#A8C7FA] cursor-pointer"
          >оглавление</button>
          {#if outlineOpen}
            <nav id="summary-outline" aria-label="оглавление саммари" class="mt-2 max-h-36 overflow-y-auto rounded-[14px] border border-white/[0.08] px-2 py-1">
              <ul>
                {#each outline as heading (heading.index)}
                  <li class="flex items-start gap-1">
                    <button
                      type="button"
                      onclick={() => navigateToHeading(heading.index)}
                      class="w-full rounded-lg py-1 pr-2 text-left text-[12px] text-[#A8C7FA] hover:bg-white/[0.06] cursor-pointer"
                      class:pl-2={heading.level <= 2}
                      class:pl-4={heading.level === 3}
                      class:pl-6={heading.level >= 4}
                    >{heading.title}</button>
                    <button
                      type="button"
                      onclick={() => copySection(heading.index)}
                      aria-label={`копировать раздел ${heading.title}`}
                      class="shrink-0 rounded-lg px-2 py-1 text-[11px] text-[#9AA0A6] hover:bg-white/[0.06] hover:text-[#E8EAED] cursor-pointer"
                    >копировать</button>
                  </li>
                {/each}
              </ul>
            </nav>
          {/if}
        </div>
      {/if}

      {#if savedMarkdown}
        <div class="mb-3 max-w-[68ch]">
          <button
            type="button"
            onclick={() => { searchOpen = !searchOpen; matchIndex = -1; }}
            aria-expanded={searchOpen}
            aria-controls={searchOpen ? "saved-summary-search" : undefined}
            class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#A8C7FA] cursor-pointer"
          >поиск по саммари</button>
          {#if searchOpen}
            <div id="saved-summary-search" role="search" aria-label="поиск по саммари" class="mt-2 flex flex-wrap items-center gap-1.5">
              <input
                type="search"
                bind:value={searchQuery}
                oninput={() => (matchIndex = -1)}
                onkeydown={(event) => {
                  if (event.key === "Enter" && !event.isComposing && !event.ctrlKey && !event.altKey && !event.metaKey) {
                    event.preventDefault();
                    stepSummaryMatch(event.shiftKey ? -1 : 1);
                  }
                }}
                aria-label="текст для поиска по саммари"
                placeholder="найти в саммари"
                class="glass-input min-w-32 flex-1 rounded-full px-3 py-1 text-[12px]"
              />
              <button type="button" aria-label="предыдущее совпадение" onclick={() => stepSummaryMatch(-1)} disabled={searchMatches.length === 0} class="glass-chip rounded-full px-2 py-1 text-[12px] disabled:opacity-40">‹</button>
              <button type="button" aria-label="следующее совпадение" onclick={() => stepSummaryMatch(1)} disabled={searchMatches.length === 0} class="glass-chip rounded-full px-2 py-1 text-[12px] disabled:opacity-40">›</button>
              {#if searchQuery.trim()}
                <span role="status" class="text-[11px] text-[#9AA0A6]">
                  {searchMatches.length === 0 ? "не найдено" : matchIndex < 0 ? `найдено: ${searchMatches.length}` : `${matchIndex + 1} из ${searchMatches.length}`}
                </span>
              {/if}
            </div>
          {/if}
        </div>
      {/if}

      <!-- Structured Markdown Blocks -->
      <article class="transcript-selectable max-w-[68ch] flex flex-col gap-3.5">
        {#each blocks as block, bIdx (bIdx)}
          {#if block.kind === "heading"}
            {#if block.level === 1 || block.level === 2}
              <h2 data-summary-heading={bIdx} tabindex="-1" data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="font-display text-[16px] font-semibold tracking-[-0.015em] text-[#F1F3F4] mt-3 first:mt-0 pb-1.5 border-b border-white/[0.07]">
                {@render renderTokens(block.tokens)}
              </h2>
            {:else if block.level === 3}
              <h3 data-summary-heading={bIdx} tabindex="-1" data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="font-display text-[14px] font-medium text-[#A8C7FA] mt-2">
                {@render renderTokens(block.tokens)}
              </h3>
            {:else}
              <h4 data-summary-heading={bIdx} tabindex="-1" data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="text-[13.5px] font-medium text-[#E8EAED] mt-1">
                {@render renderTokens(block.tokens)}
              </h4>
            {/if}
          {:else if block.kind === "paragraph"}
            <p data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="text-[15px] leading-[1.7] text-[#E8EAED]/92">
              {@render renderTokens(block.tokens)}
            </p>
          {:else if block.kind === "list"}
            {#if block.ordered}
              <ol data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="flex flex-col gap-2 pl-5 list-decimal marker:text-[#9AA0A6] text-[15px] leading-[1.68] text-[#E8EAED]/92">
                {#each block.items as item, iIdx (iIdx)}
                  <li class="pl-1">
                    {@render renderTokens(item)}
                  </li>
                {/each}
              </ol>
            {:else}
              <ul data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="flex flex-col gap-2 text-[15px] leading-[1.68] text-[#E8EAED]/92">
                {#each block.items as item, iIdx (iIdx)}
                  {@const task = block.tasks?.[iIdx]}
                  <li class="flex items-start gap-2.5">
                    {#if task}
                      <button
                        type="button"
                        role="checkbox"
                        aria-checked={task.checked}
                        aria-labelledby={`summary-task-${task.sourceLine}`}
                        onclick={() => changeSummaryTask(task)}
                        disabled={!savedMarkdown || editingSavedSummary || savingTask || savingSummaryEdit}
                        class="mt-1 flex h-4 w-4 shrink-0 items-center justify-center rounded border border-[#A8C7FA]/55 text-[11px] text-[#A8C7FA] hover:bg-[#A8C7FA]/15 disabled:opacity-50 cursor-pointer"
                      >{task.checked ? "✓" : ""}</button>
                      <span id={`summary-task-${task.sourceLine}`} class="flex-1">{@render renderTokens(item)}</span>
                    {:else}
                      <span class="mt-2.5 h-1.5 w-1.5 rounded-full bg-[#A8C7FA]/65 shrink-0"></span>
                      <span class="flex-1">{@render renderTokens(item)}</span>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
          {:else if block.kind === "quote"}
            <blockquote data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="border-l-2 border-[#A8C7FA]/45 pl-4 py-0.5 text-[14.5px] leading-[1.65] text-[#C8CDD4]">
              {@render renderTokens(block.tokens)}
            </blockquote>
          {:else if block.kind === "code"}
            <pre data-summary-block={bIdx} class:summary-match={activeMatch === bIdx} class="rounded-[12px] bg-[#090D14]/70 border border-white/[0.09] p-3.5 overflow-x-auto font-mono-tabular text-[12.5px] leading-relaxed text-[#E8EAED]"><code>{block.text}</code></pre>
          {:else if block.kind === "divider"}
            <hr class="border-white/[0.08] my-1" />
          {/if}
        {/each}

        {#if isStreamingThisProject}
          <div class="flex items-center gap-2 pt-1 text-[12px] text-[#9AA0A6]">
            <span class="calm-pulse inline-block h-3.5 w-1.5 rounded-full bg-[#A8C7FA]"></span>
            {#if !displayMarkdown}
              <span>ожидаем первые токены от модели</span>
            {/if}
          </div>
        {/if}
      </article>
    {:else}
      <!-- Calm empty state -->
      <div class="h-full min-h-[280px] flex flex-col items-center justify-center text-center px-6">
        <div class="h-12 w-12 rounded-[16px] bg-white/[0.05] border border-white/[0.1] flex items-center justify-center text-[#A8C7FA] mb-4">
          <svg class="h-5 w-5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5">
            <path d="M12 3l2.1 6.2L20.3 11.3l-6.2 2.1L12 19.6l-2.1-6.2-6.2-2.1 6.2-2.1L12 3z" stroke-linejoin="round" />
          </svg>
        </div>

        <p class="font-display text-[15px] font-medium text-[#E8EAED]">
          {hasSegments ? "конспект встречи по расшифровке" : "сначала завершите расшифровку"}
        </p>

        <p class="mt-1.5 text-[13px] text-[#9AA0A6] max-w-[44ch] leading-relaxed">
          {#if !hasSegments}
            как только появятся первые реплики, вы сможете запустить дополнительные прогоны и собрать структурированное саммари
          {:else if !appStore.isAiConfigured}
            подключите локальный сервер (LM Studio, Ollama, llama-server) или OpenAI-совместимый API в настройках
          {:else}
            ии сопоставит все прогоны, учтёт словарь терминов и расставит кликабельные таймкоды [MM:SS] по итогам встречи
          {/if}
        </p>

        {#if hasSegments}
          <div class="mt-5 flex flex-wrap items-center justify-center gap-2.5">
            {#if !appStore.isAiConfigured}
              <button
                type="button"
                onclick={() => appStore.openSettings("ai")}
                class="glass-btn-primary rounded-full px-5 py-2 text-[13px] font-medium cursor-pointer"
              >
                настроить ии
              </button>
            {:else}
              <button
                type="button"
                onclick={() => appStore.startSummarization()}
                class="glass-btn-primary rounded-full px-5 py-2 text-[13px] font-medium cursor-pointer"
              >
                сделать саммари
              </button>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .summary-match {
    outline: 2px solid #A8C7FA;
    outline-offset: 3px;
  }
</style>
