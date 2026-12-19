<script lang="ts">
  import { exportTranscript, extractErrorMessage, pickExportDestination } from "../api";
  import { appStore } from "../state.svelte";
  import type { ExportFormat } from "../types";

  let { speakerId = null }: { speakerId?: number | null } = $props();
  let open = $state(false);
  let canExportSpeaker = $derived(
    speakerId !== null && !appStore.pipeline.active &&
    appStore.activeProject?.segments.some((segment) => segment.speakerId === speakerId),
  );
  let exporting = $state(false);

  const formats: { id: ExportFormat; label: string; hint: string }[] = [
    { id: "srt", label: "SRT", hint: "субтитры с таймкодами" },
    { id: "vtt", label: "VTT", hint: "веб-субтитры WebVTT" },
    { id: "txt", label: "TXT", hint: "чистый текст со спикерами" },
    { id: "md", label: "MD", hint: "конспект в Markdown" },
    { id: "json", label: "JSON", hint: "полные данные и слова" },
  ];

  const speakerFormats: { id: ExportFormat; label: string }[] = [
    { id: "txt", label: "TXT" },
    { id: "srt", label: "SRT" },
    { id: "vtt", label: "VTT" },
  ];

  async function handleExport(fmt: ExportFormat, onlySpeakerId?: number) {
    const project = appStore.activeProject?.summary;
    if (!project || exporting || (onlySpeakerId !== undefined && !canExportSpeaker)) return;
    const { id, title } = project;
    const exportTitle = onlySpeakerId === undefined
      ? title
      : `${title} — ${appStore.speakerNameMap.get(onlySpeakerId) ?? `спикер ${onlySpeakerId}`}`;
    open = false;
    exporting = true;
    try {
      const dest = await pickExportDestination(exportTitle, fmt);
      if (!dest) return;
      await exportTranscript(id, fmt, dest, onlySpeakerId);
      appStore.showToast(`сохранено в ${fmt.toUpperCase()}`, "success");
    } catch (err) {
      appStore.showToast(extractErrorMessage(err), "error");
    } finally {
      exporting = false;
    }
  }

  async function handleExportBundle() {
    open = false;
    exporting = true;
    try {
      await appStore.exportMultipassFile();
    } finally {
      exporting = false;
    }
  }
</script>

<div class="relative shrink-0">
  <button
    type="button"
    disabled={exporting || !appStore.activeProject || appStore.activeProject.segments.length === 0}
    onclick={() => (open = !open)}
    class="glass-chip rounded-full px-3 py-1.5 text-[12px] text-[#E8EAED] disabled:opacity-40 cursor-pointer flex items-center gap-1.5"
  >
    <svg class="h-3.5 w-3.5 text-[#9AA0A6]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
      <path d="M8 2.5v7.5m0 0l-2.8-2.8M8 10l2.8-2.8" stroke-linecap="round" stroke-linejoin="round" />
      <path d="M3 11.8v1.2a1 1 0 001 1h8a1 1 0 001-1v-1.2" stroke-linecap="round" />
    </svg>
    <span>экспорт</span>
    <svg
      class={`h-3 w-3 text-[#9AA0A6] calm-transition ${open ? "rotate-180" : ""}`}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
    >
      <path d="M4.5 6.5L8 10l3.5-3.5" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  </button>

  {#if open}
    <button
      type="button"
      aria-label="закрыть меню"
      onclick={() => (open = false)}
      class="fixed inset-0 z-30 cursor-default"
    ></button>

    <div
      class="glass-floating absolute right-0 mt-2 w-60 rounded-[18px] p-1.5 z-40 flex flex-col gap-0.5"
    >
      {#each formats as fmt (fmt.id)}
        <button
          type="button"
          onclick={() => handleExport(fmt.id)}
          class="w-full rounded-[12px] px-3 py-2 text-left hover:bg-white/[0.08] calm-transition flex items-center justify-between gap-2 cursor-pointer"
        >
          <span class="text-[12px] text-[#9AA0A6]">{fmt.hint}</span>
          <span class="font-mono-tabular text-[11px] text-[#A8C7FA]">{fmt.label}</span>
        </button>
      {/each}

      {#if canExportSpeaker && speakerId !== null}
        <div class="my-1 border-t border-white/[0.08]"></div>
        <div role="group" aria-label="экспорт реплик выбранного спикера" class="rounded-[12px] px-3 py-1.5">
          <p class="mb-1.5 text-[12px] text-[#E8EAED]" title="независимо от текстового поиска">все реплики выбранного спикера</p>
          <div class="flex flex-wrap gap-1">
            {#each speakerFormats as fmt (fmt.id)}
              <button
                type="button"
                onclick={() => speakerId !== null && handleExport(fmt.id, speakerId)}
                aria-label={`экспорт реплик выбранного спикера в ${fmt.label}`}
                class="glass-chip rounded-full px-2.5 py-0.5 font-mono-tabular text-[11px] text-[#A8C7FA] cursor-pointer"
              >{fmt.label}</button>
            {/each}
          </div>
        </div>
      {/if}

      {#if appStore.completedPassCount > 1}
        <div class="my-1 border-t border-white/[0.08]"></div>
        <button
          type="button"
          onclick={handleExportBundle}
          class="w-full rounded-[12px] px-3 py-2 text-left hover:bg-white/[0.08] calm-transition flex items-center justify-between gap-2 cursor-pointer"
        >
          <span class="text-[12px] text-[#E8EAED]">общий файл прогонов</span>
          <span class="font-mono-tabular text-[11px] text-[#81C995]">MD</span>
        </button>
      {/if}
    </div>
  {/if}
</div>
