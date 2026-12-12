<script lang="ts">
  import { pickMediaFile } from "../api";
  import { formatRelativeDate, formatTimestamp } from "../format";
  import { appStore } from "../state.svelte";

  interface Props {
    isDragHovering: boolean;
  }

  let { isDragHovering }: Props = $props();

  async function handleSelectFile() {
    const path = await pickMediaFile();
    if (path) {
      await appStore.startMediaTranscription(path);
    }
  }

  let recentProjects = $derived(appStore.projects.slice(0, 6));
</script>

<div class="flex flex-1 flex-col items-center justify-center overflow-y-auto px-6 py-8">
  <div class="w-full max-w-[740px] flex flex-col gap-5">
    <!-- Calm inline onboarding card when ffmpeg or GGUF model is missing -->
    {#if appStore.ready && appStore.needsOnboarding}
      <div class="glass-panel rounded-3xl p-5 flex flex-col gap-3">
        <div class="flex items-center justify-between gap-4">
          <div>
            <p class="text-[14px] font-medium text-[#E8EAED]">
              подготовка к локальной расшифровке
            </p>
            <p class="text-[13px] text-[#9AA0A6] mt-0.5">
              всё работает офлайн на вашем компьютере — выберите или загрузите недостающие компоненты
            </p>
          </div>
          <button
            type="button"
            onclick={() => appStore.openSettings("models")}
            class="shrink-0 rounded-full bg-[#A8C7FA]/18 border border-[#A8C7FA]/35 px-4 py-1.5 text-[13px] text-[#A8C7FA] hover:bg-[#A8C7FA]/25 calm-transition cursor-pointer"
          >
            открыть настройки
          </button>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5 pt-1">
          <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] px-3.5 py-2.5 flex items-center justify-between">
            <div class="flex items-center gap-2.5">
              <span
                class="h-2 w-2 rounded-full"
                class:bg-[#81C995]={appStore.ffmpeg.found}
                class:bg-[#FDD663]={!appStore.ffmpeg.found}
              ></span>
              <span class="text-[13px] text-[#E8EAED]">ffmpeg</span>
            </div>
            <span class="text-[12px] text-[#9AA0A6]">
              {appStore.ffmpeg.found ? "готов" : "нужно указать путь"}
            </span>
          </div>

          <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] px-3.5 py-2.5 flex items-center justify-between">
            <div class="flex items-center gap-2.5">
              <span
                class="h-2 w-2 rounded-full"
                class:bg-[#81C995]={appStore.hasAsrModel}
                class:bg-[#FDD663]={!appStore.hasAsrModel}
              ></span>
              <span class="text-[13px] text-[#E8EAED]">модель GGUF (Orukeet)</span>
            </div>
            <span class="text-[12px] text-[#9AA0A6]">
              {appStore.hasAsrModel ? `${appStore.asrModels.length} шт` : "скачать в настройках"}
            </span>
          </div>
        </div>
      </div>
    {/if}

    <!-- Main calm Frosted Glass dropzone -->
    <div
      class={`glass-panel rounded-3xl p-10 flex flex-col items-center justify-center text-center calm-transition ${
        isDragHovering ? "border-[#A8C7FA] bg-white/[0.09]" : ""
      }`}
    >
      <div
        class="h-14 w-14 rounded-2xl bg-white/[0.06] border border-white/10 flex items-center justify-center mb-5 text-[#A8C7FA]"
      >
        <svg class="h-6 w-6" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
          <path d="M12 16V4m0 0l-4 4m4-4l4 4" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M4 16v2a2 2 0 002 2h12a2 2 0 002-2v-2" stroke-linecap="round" />
        </svg>
      </div>

      <h1 class="font-display text-[20px] font-medium tracking-[-0.015em] text-[#E8EAED]">
        {isDragHovering ? "отпустите файл для запуска" : "перетащите видео митапа сюда"}
      </h1>

      <p class="mt-2 text-[13px] text-[#9AA0A6] max-w-[44ch] leading-relaxed">
        звук извлекается потоково без временных копий · расшифровка и разделение спикеров выполняются локально
      </p>

      <div class="mt-6 flex flex-wrap items-center justify-center gap-3">
        <button
          type="button"
          onclick={handleSelectFile}
          class="rounded-full bg-[#A8C7FA] text-[#0B0E14] font-medium px-6 py-2.5 text-[14px] hover:bg-[#bdd5fc] calm-transition cursor-pointer"
        >
          выбрать файл
        </button>

        <button
          type="button"
          onclick={() => (appStore.vocabOpen = true)}
          class="glass-chip rounded-full px-5 py-2.5 text-[13px] text-[#E8EAED]/90 cursor-pointer"
        >
          словарь терминов{appStore.enabledVocabCount > 0 ? ` (${appStore.enabledVocabCount})` : ""}
        </button>
      </div>

      <p class="mt-6 font-mono-tabular text-[11px] text-[#9AA0A6]/75">
        mp4 · mkv · mov · webm · avi · mp3 · wav · m4a · flac
      </p>
    </div>

    <!-- Quiet recent meetups strip -->
    {#if recentProjects.length > 0}
      <div class="flex flex-col gap-2.5 pt-1">
        <div class="flex items-center justify-between px-1">
          <span class="text-[12px] text-[#9AA0A6]">недавние митапы</span>
          {#if appStore.projects.length > 6}
            <button
              type="button"
              onclick={() => (appStore.projectsOpen = true)}
              class="text-[12px] text-[#A8C7FA] hover:underline cursor-pointer"
            >
              все проекты ({appStore.projects.length})
            </button>
          {/if}
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
          {#each recentProjects as proj (proj.id)}
            <button
              type="button"
              onclick={() => appStore.openProject(proj.id)}
              class="glass-panel rounded-2xl px-4 py-3 text-left hover:bg-white/[0.09] hover:border-white/15 calm-transition cursor-pointer flex items-center justify-between gap-3"
            >
              <div class="min-w-0">
                <p class="text-[14px] text-[#E8EAED] truncate">{proj.title}</p>
                <p class="text-[12px] text-[#9AA0A6] mt-0.5 flex items-center gap-2">
                  <span>{formatRelativeDate(proj.updatedAt)}</span>
                  {#if proj.speakerCount > 0}
                    <span>·</span>
                    <span>спикеров: {proj.speakerCount}</span>
                  {/if}
                </p>
              </div>
              <span class="font-mono-tabular text-[12px] text-[#9AA0A6] shrink-0">
                {formatTimestamp(proj.durationMs)}
              </span>
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </div>
</div>
