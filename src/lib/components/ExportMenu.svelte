<script lang="ts">
  import { exportTranscript, extractErrorMessage, pickExportDestination } from "../api";
  import { appStore } from "../state.svelte";
  import type { ExportFormat } from "../types";

  let open = $state(false);
  let exporting = $state(false);

  const formats: { id: ExportFormat; label: string; hint: string }[] = [
    { id: "srt", label: "SRT", hint: "субтитры с таймкодами" },
    { id: "vtt", label: "VTT", hint: "веб-субтитры WebVTT" },
    { id: "txt", label: "TXT", hint: "чистый текст со спикерами" },
    { id: "md", label: "MD", hint: "конспект в Markdown" },
    { id: "json", label: "JSON", hint: "полные данные и слова" },
  ];

  async function handleExport(fmt: ExportFormat) {
    if (!appStore.activeProject) return;
    open = false;
    exporting = true;
    try {
      const dest = await pickExportDestination(appStore.activeProject.summary.title, fmt);
      if (!dest) return;
      await exportTranscript(appStore.activeProject.summary.id, fmt, dest);
      appStore.showToast(`сохранено в ${fmt.toUpperCase()}`, "success");
    } catch (err) {
      appStore.showToast(extractErrorMessage(err), "error");
    } finally {
      exporting = false;
    }
  }
</script>

<div class="relative">
  <button
    type="button"
    disabled={exporting || !appStore.activeProject || appStore.activeProject.segments.length === 0}
    onclick={() => (open = !open)}
    class="glass-chip rounded-full px-3.5 py-1.5 text-[12px] text-[#E8EAED] disabled:opacity-40 cursor-pointer flex items-center gap-1.5"
  >
    <span>экспорт</span>
    <svg class="h-3 w-3 text-[#9AA0A6]" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
      <path d="M4.5 6.5L8 10l3.5-3.5" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  </button>

  {#if open}
    <!-- Backdrop click closer -->
    <button
      type="button"
      aria-label="закрыть меню"
      onclick={() => (open = false)}
      class="fixed inset-0 z-30 cursor-default"
    ></button>

    <div
      class="glass-floating absolute right-0 mt-2 w-56 rounded-2xl p-1.5 z-40 flex flex-col gap-0.5"
    >
      {#each formats as fmt (fmt.id)}
        <button
          type="button"
          onclick={() => handleExport(fmt.id)}
          class="w-full rounded-xl px-3 py-2 text-left hover:bg-white/[0.09] calm-transition flex items-center justify-between gap-2 cursor-pointer"
        >
          <span class="text-[12px] text-[#9AA0A6]">{fmt.hint}</span>
          <span class="font-mono-tabular text-[11px] text-[#A8C7FA]">{fmt.label}</span>
        </button>
      {/each}
    </div>
  {/if}
</div>
