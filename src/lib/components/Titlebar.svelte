<script lang="ts">
  import { windowClose, windowMinimize, windowToggleMaximize } from "../api";
  import { appStore } from "../state.svelte";

  function handleWordmarkClick() {
    appStore.closeWorkspace();
  }
</script>

<header
  data-tauri-drag-region
  class="flex h-11 shrink-0 items-center justify-between px-4 select-none border-b border-white/[0.07] bg-white/[0.015]"
>
  <!-- Left: quiet brand wordmark `meetup.` (the ONLY trailing period in UI chrome) -->
  <div class="flex items-center gap-2.5 min-w-0" data-tauri-drag-region>
    <button
      type="button"
      onclick={handleWordmarkClick}
      class="font-display text-[17px] font-semibold tracking-[-0.025em] text-[#E8EAED] hover:text-white calm-transition cursor-pointer px-1.5 py-0.5 rounded-lg shrink-0"
      title="на главную"
    >
      meetup<span class="text-[#A8C7FA]">.</span>
    </button>

    {#if appStore.activeProject}
      <svg
        class="h-3.5 w-3.5 text-white/20 shrink-0"
        viewBox="0 0 16 16"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
      >
        <path d="M6 3.5L10.5 8 6 12.5" stroke-linecap="round" stroke-linejoin="round" />
      </svg>

      <span
        class="max-w-[240px] xl:max-w-[340px] truncate text-[13px] text-[#9AA0A6]"
        title={appStore.activeProject.summary.title}
      >
        {appStore.activeProject.summary.title}
      </span>

      {#if appStore.completedPassCount > 1}
        <span class="hidden md:inline-flex items-center rounded-full bg-[#A8C7FA]/12 border border-[#A8C7FA]/25 px-2 py-0.5 font-mono-tabular text-[10.5px] text-[#A8C7FA] shrink-0">
          прогонов: {appStore.completedPassCount}
        </span>
      {/if}
    {/if}
  </div>

  <!-- Right: minimal calm navigation pills + native frameless window controls -->
  <div class="flex items-center gap-1.5 shrink-0">
    {#if appStore.activeProject && appStore.stagedRecordings.length > 0}
      {@const recording = appStore.stagedRecordings[0]}
      <button
        type="button"
        onclick={() => appStore.startStagedRecording(recording)}
        disabled={appStore.pipeline.active}
        aria-label={`расшифровать следующий подготовленный файл: ${recording.name}`}
        title={`далее: ${recording.name}`}
        class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#A8C7FA] flex items-center gap-1.5 cursor-pointer disabled:opacity-40"
      >
        <span class="max-w-[108px] xl:max-w-[168px] truncate">далее: {recording.name}</span>
        <span class="font-mono-tabular text-[11px] text-[#9AA0A6]">{appStore.stagedRecordings.length}</span>
      </button>
    {/if}
    <button
      type="button"
      onclick={() => (appStore.projectsOpen = !appStore.projectsOpen)}
      class={`glass-chip rounded-full px-3 py-1 text-[12.5px] flex items-center gap-1.5 cursor-pointer ${
        appStore.projectsOpen
          ? "!border-[#A8C7FA]/45 !bg-[#A8C7FA]/14 text-[#A8C7FA]"
          : "text-[#E8EAED]/90"
      }`}
    >
      <svg class="h-3.5 w-3.5 opacity-75" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
        <path d="M2.5 4.2A1.2 1.2 0 013.7 3h2.6l1.2 1.4h4.8a1.2 1.2 0 011.2 1.2v6.2a1.2 1.2 0 01-1.2 1.2H3.7a1.2 1.2 0 01-1.2-1.2V4.2z" />
      </svg>
      <span>проекты</span>
      {#if appStore.projects.length > 0}
        <span class="font-mono-tabular text-[11px] text-[#9AA0A6]">
          {appStore.projects.length}
        </span>
      {/if}
    </button>

    <button
      type="button"
      onclick={() => (appStore.vocabOpen = true)}
      class="glass-chip rounded-full px-3 py-1 text-[12.5px] text-[#E8EAED]/90 flex items-center gap-1.5 cursor-pointer"
    >
      <svg class="h-3.5 w-3.5 opacity-75" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
        <path d="M3 3.5h4.2c1 0 1.8.8 1.8 1.8v7.7c0-.8-.7-1.5-1.5-1.5H3V3.5z" stroke-linejoin="round" />
        <path d="M13 3.5H8.8c-1 0-1.8.8-1.8 1.8v7.7c0-.8.7-1.5 1.5-1.5H13V3.5z" stroke-linejoin="round" />
      </svg>
      <span>словарь</span>
      {#if appStore.enabledVocabCount > 0}
        <span
          class="h-1.5 w-1.5 rounded-full bg-[#A8C7FA]"
          title="активные профили словаря"
        ></span>
      {/if}
    </button>

    <button
      type="button"
      onclick={() => appStore.openSettings("models")}
      class="glass-chip rounded-full px-3 py-1 text-[12.5px] text-[#E8EAED]/90 flex items-center gap-1.5 cursor-pointer"
    >
      <svg class="h-3.5 w-3.5 opacity-75" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
        <circle cx="8" cy="8" r="2.2" />
        <path d="M8 2.2v1.3M8 12.5v1.3M2.2 8h1.3M12.5 8h1.3M3.9 3.9l.9.9M11.2 11.2l.9.9M12.1 3.9l-.9.9M4.8 11.2l-.9.9" stroke-linecap="round" />
      </svg>
      <span>настройки</span>
      {#if appStore.needsOnboarding}
        <span class="h-1.5 w-1.5 rounded-full bg-[#FDD663]" title="требуется настройка"></span>
      {/if}
    </button>

    <div class="mx-1 h-4 w-px bg-white/10"></div>

    <div class="flex items-center gap-0.5">
      <button
        type="button"
        onclick={windowMinimize}
        aria-label="свернуть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] calm-transition cursor-pointer"
      >
        <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M3.5 8.5h9" stroke-linecap="round" />
        </svg>
      </button>

      <button
        type="button"
        onclick={windowToggleMaximize}
        aria-label="развернуть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] calm-transition cursor-pointer"
      >
        <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <rect x="3" y="3" width="10" height="10" rx="2.2" />
        </svg>
      </button>

      <button
        type="button"
        onclick={windowClose}
        aria-label="закрыть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#F28B82] hover:bg-[#F28B82]/15 calm-transition cursor-pointer"
      >
        <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </div>
</header>
