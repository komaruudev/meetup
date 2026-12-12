<script lang="ts">
  import { windowClose, windowMinimize, windowToggleMaximize } from "../api";
  import { appStore } from "../state.svelte";

  function handleWordmarkClick() {
    appStore.closeWorkspace();
  }
</script>

<header
  data-tauri-drag-region
  class="flex h-12 shrink-0 items-center justify-between px-4 select-none border-b border-white/[0.06]"
>
  <!-- Left: quiet brand wordmark `meetup.` -->
  <div class="flex items-center gap-3" data-tauri-drag-region>
    <button
      type="button"
      onclick={handleWordmarkClick}
      class="font-display text-[17px] font-semibold tracking-[-0.02em] text-[#E8EAED] hover:text-white calm-transition cursor-pointer px-1.5 py-0.5 rounded-lg"
      title="на главную"
    >
      meetup<span class="text-[#A8C7FA]">.</span>
    </button>

    {#if appStore.activeProject}
      <span class="text-white/20 text-xs">/</span>
      <span
        class="max-w-[260px] truncate text-[13px] text-[#9AA0A6]"
        title={appStore.activeProject.summary.title}
      >
        {appStore.activeProject.summary.title}
      </span>
    {/if}
  </div>

  <!-- Center-right: calm navigation pills -->
  <div class="flex items-center gap-1.5">
    <button
      type="button"
      onclick={() => (appStore.projectsOpen = !appStore.projectsOpen)}
      class="glass-chip rounded-full px-3.5 py-1 text-[13px] text-[#E8EAED]/90 flex items-center gap-1.5 cursor-pointer"
      class:border-[#A8C7FA]={appStore.projectsOpen}
    >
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
      class="glass-chip rounded-full px-3.5 py-1 text-[13px] text-[#E8EAED]/90 flex items-center gap-1.5 cursor-pointer"
    >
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
      class="glass-chip rounded-full px-3.5 py-1 text-[13px] text-[#E8EAED]/90 flex items-center gap-1.5 cursor-pointer"
    >
      <span>настройки</span>
      {#if appStore.needsOnboarding}
        <span class="h-1.5 w-1.5 rounded-full bg-[#FDD663]"></span>
      {/if}
    </button>

    <!-- Subtle divider -->
    <div class="mx-1.5 h-4 w-px bg-white/10"></div>

    <!-- Native frameless window controls -->
    <div class="flex items-center gap-1">
      <button
        type="button"
        onclick={windowMinimize}
        aria-label="свернуть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
      >
        <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
          <path d="M3.5 8.5h9" stroke-linecap="round" />
        </svg>
      </button>

      <button
        type="button"
        onclick={windowToggleMaximize}
        aria-label="развернуть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
      >
        <svg class="h-3 w-3" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <rect x="3" y="3" width="10" height="10" rx="2" />
        </svg>
      </button>

      <button
        type="button"
        onclick={windowClose}
        aria-label="закрыть"
        class="h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#F28B82] hover:bg-[#F28B82]/15 calm-transition cursor-pointer"
      >
        <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
          <path d="M4 4l8 8M12 4l-8 8" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </div>
</header>
