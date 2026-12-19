<script lang="ts">
  import { extractErrorMessage, pickMediaFile, pickMediaFiles } from "../api";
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

  let pickingFiles = $state(false);

  async function stageFiles() {
    if (pickingFiles) return;
    pickingFiles = true;
    try {
      const paths = await pickMediaFiles();
      appStore.stageRecordings(paths, navigator.userAgent.includes("Windows"));
    } catch (error) {
      appStore.showToast(extractErrorMessage(error), "error");
    } finally {
      pickingFiles = false;
    }
  }

  let recentProjects = $derived(appStore.projects.slice(0, 6));
</script>

<div class="flex flex-1 flex-col items-center justify-center overflow-y-auto px-6 py-8">
  <div class="w-full max-w-[760px] flex flex-col gap-5">
    <!-- Calm inline onboarding strip when ffmpeg or GGUF model is missing -->
    {#if appStore.ready && appStore.needsOnboarding}
      <div class="glass-panel rounded-[24px] p-5 flex flex-col gap-3.5">
        <div class="flex flex-wrap items-center justify-between gap-4">
          <div>
            <p class="font-display text-[14.5px] font-medium text-[#E8EAED]">
              подготовка к локальной расшифровке
            </p>
            <p class="text-[12.5px] text-[#9AA0A6] mt-0.5">
              всё работает офлайн на вашем компьютере — выберите или загрузите недостающие компоненты
            </p>
          </div>
          <button
            type="button"
            onclick={() => appStore.openSettings("models")}
            class="glass-btn-tonal shrink-0 rounded-full px-4 py-1.5 text-[12.5px] font-medium cursor-pointer"
          >
            открыть настройки
          </button>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 pt-2 border-t border-white/[0.07]">
          <div class="flex items-center justify-between gap-2 px-1">
            <div class="flex items-center gap-2.5">
              <span
                class="h-2 w-2 rounded-full"
                class:bg-[#81C995]={appStore.ffmpeg.found}
                class:bg-[#FDD663]={!appStore.ffmpeg.found}
              ></span>
              <span class="text-[13px] text-[#E8EAED]">FFmpeg</span>
            </div>
            <span class="text-[12px] text-[#9AA0A6]">
              {appStore.ffmpeg.found ? "готов" : "нужно указать путь"}
            </span>
          </div>

          <div class="flex items-center justify-between gap-2 px-1 sm:border-l sm:border-white/[0.07] sm:pl-4">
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

    <!-- Main flagship Frosted Glass dropzone -->
    <div
      class={`glass-panel rounded-[24px] px-10 py-11 flex flex-col items-center justify-center text-center calm-transition ${
        isDragHovering ? "!border-[#A8C7FA]/75 !bg-[#A8C7FA]/[0.08]" : ""
      }`}
    >
      <div
        class="h-14 w-14 rounded-[18px] bg-white/[0.06] border border-white/[0.12] shadow-[inset_0_1px_0_rgba(255,255,255,0.14)] flex items-center justify-center mb-5 text-[#A8C7FA]"
      >
        <svg class="h-6 w-6" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M12 16V4m0 0l-4 4m4-4l4 4" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M4 16v2a2 2 0 002 2h12a2 2 0 002-2v-2" stroke-linecap="round" />
        </svg>
      </div>

      <h1 class="font-display text-[21px] font-medium tracking-[-0.02em] text-[#E8EAED]">
        {isDragHovering ? "один файл запускается, несколько добавляются в список" : "перетащите аудио или видео сюда"}
      </h1>

      <p class="mt-2 text-[13px] text-[#9AA0A6] max-w-[46ch] leading-relaxed">
        звук извлекается потоково без временных копий · расшифровка, разделение спикеров, мультипроход и ии-саммари
      </p>

      <div class="mt-6 flex flex-wrap items-center justify-center gap-2.5">
        <button
          type="button"
          onclick={handleSelectFile}
          class="glass-btn-primary rounded-full font-medium px-6 py-2.5 text-[13.5px] cursor-pointer"
        >
          выбрать файл
        </button>

        <button
          type="button"
          onclick={() => (appStore.vocabOpen = true)}
          class="glass-chip rounded-full px-4 py-2.5 text-[13px] text-[#E8EAED]/90 cursor-pointer"
        >
          словарь терминов{appStore.enabledVocabCount > 0 ? ` (${appStore.enabledVocabCount})` : ""}
        </button>

        <button
          type="button"
          onclick={() => appStore.openSettings("ai")}
          class="glass-chip rounded-full px-4 py-2.5 text-[13px] text-[#E8EAED]/90 cursor-pointer flex items-center gap-1.5"
        >
          <span
            class={`h-1.5 w-1.5 rounded-full ${
              appStore.isAiConfigured ? "bg-[#81C995]" : "bg-white/30"
            }`}
          ></span>
          <span>ии и саммари</span>
        </button>
      </div>

      <p class="mt-6 font-mono-tabular text-[11px] text-[#9AA0A6]/70">
        mp4 · mkv · mov · webm · avi · mp3 · wav · m4a · flac
      </p>
    </div>

    <section aria-label="файлы к расшифровке" class="glass-panel rounded-[24px] p-4">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h2 class="text-[13px] text-[#E8EAED]">файлы к расшифровке</h2>
        <button type="button" onclick={stageFiles} disabled={pickingFiles} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-40">
          выбрать несколько файлов
        </button>
      </div>
      <p class="mt-1 text-[12px] text-[#9AA0A6]">каждый файл запускается вручную, список хранится до закрытия приложения</p>
      {#if appStore.stagedRecordings.length > 0}
        <ul class="mt-2 flex max-h-48 flex-col gap-1 overflow-y-auto" aria-label="подготовленные файлы">
          {#each appStore.stagedRecordings as recording (recording.path)}
            <li class="flex items-center gap-2 rounded-xl bg-white/[0.045] px-3 py-1.5">
              <span class="min-w-0 flex-1 truncate text-[12px] text-[#E8EAED]" title={recording.name}>{recording.name}</span>
              <button
                type="button"
                onclick={() => appStore.startStagedRecording(recording)}
                disabled={appStore.pipeline.active}
                aria-label={`расшифровать ${recording.name}`}
                class="glass-btn-tonal rounded-full px-2.5 py-0.5 text-[12px] cursor-pointer disabled:opacity-40"
              >расшифровать</button>
              <button
                type="button"
                onclick={() => appStore.removeStagedRecording(recording)}
                aria-label={`убрать из списка ${recording.name}`}
                class="shrink-0 rounded-full px-2 py-0.5 text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] cursor-pointer"
              >×</button>
            </li>
          {/each}
        </ul>
        <button type="button" onclick={() => appStore.clearStagedRecordings()} class="mt-2 px-2 text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] cursor-pointer">
          очистить список
        </button>
      {/if}
    </section>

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
              class="glass-panel rounded-[18px] px-4 py-3 text-left hover:bg-white/[0.08] hover:border-white/[0.16] calm-transition cursor-pointer flex items-center justify-between gap-3"
            >
              <div class="min-w-0">
                <p class="text-[14px] text-[#E8EAED] truncate">{proj.title}</p>
                <div class="text-[11.5px] text-[#9AA0A6] mt-0.5 flex flex-wrap items-center gap-1.5">
                  <span>{formatRelativeDate(proj.updatedAt)}</span>
                  {#if proj.speakerCount > 0}
                    <span>·</span>
                    <span>спикеров: {proj.speakerCount}</span>
                  {/if}
                  {#if proj.extraPassCount > 0}
                    <span>·</span>
                    <span class="text-[#A8C7FA]">прогонов: {1 + proj.extraPassCount}</span>
                  {/if}
                  {#if proj.hasAiSummary}
                    <span>·</span>
                    <span class="text-[#81C995]">саммари</span>
                  {/if}
                </div>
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
