<script lang="ts">
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { onMount } from "svelte";

  import Dropzone from "./lib/components/Dropzone.svelte";
  import ProjectsDrawer from "./lib/components/ProjectsDrawer.svelte";
  import SettingsModal from "./lib/components/SettingsModal.svelte";
  import StatusPill from "./lib/components/StatusPill.svelte";
  import Titlebar from "./lib/components/Titlebar.svelte";
  import TranscriptPane from "./lib/components/TranscriptPane.svelte";
  import VideoPlayer from "./lib/components/VideoPlayer.svelte";
  import VocabularyModal from "./lib/components/VocabularyModal.svelte";
  import { isSupportedMediaPath } from "./lib/format";
  import { appStore } from "./lib/state.svelte";

  let isDragHovering = $state(false);

  function handleDroppedRecordings(paths: string[]) {
    const supported = paths.filter(isSupportedMediaPath);
    if (supported.length === 0) {
      if (paths.length > 0) appStore.showToast("формат файла не поддерживается", "error");
      return;
    }
    if (paths.length > 1) {
      const added = appStore.stageRecordings(supported, navigator.userAgent.includes("Windows"));
      if (added > 0) {
        const where = appStore.activeProject ? ", список на начальном экране" : "";
        appStore.showToast(`добавлено файлов: ${added}${where}`, "info");
      } else {
        appStore.showToast("эти файлы уже в списке", "info");
      }
      return;
    }
    if (appStore.pipeline.active) {
      appStore.showToast("сначала завершите текущую обработку", "info");
      return;
    }
    void appStore.startMediaTranscription(supported[0]);
  }

  onMount(() => {
    void appStore.init();

    let unlisten: (() => void) | null = null;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "over" || event.payload.type === "enter") {
          isDragHovering = true;
        } else if (event.payload.type === "leave") {
          isDragHovering = false;
        } else if (event.payload.type === "drop") {
          isDragHovering = false;
          handleDroppedRecordings(event.payload.paths);
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {
        // Ignore when running outside Tauri webview (e.g., vite preview)
      });

    return () => {
      if (unlisten) unlisten();
    };
  });
</script>

<div class="glass-shell flex h-screen w-screen flex-col overflow-hidden text-[#E8EAED]">
  <Titlebar />

  <main class="relative flex flex-1 min-h-0 overflow-hidden">
    {#if appStore.activeProject}
      <!-- Split-View Studio: sticky 16:9 media stage left + transcript / AI summary studio right -->
      <div
        class="grid flex-1 min-h-0 grid-cols-1 lg:grid-cols-[minmax(390px,43%)_1fr] gap-4 p-4 overflow-hidden"
      >
        <div class="min-h-0 overflow-y-auto pr-0.5">
          <VideoPlayer />
        </div>
        <TranscriptPane />
      </div>
    {:else}
      <Dropzone {isDragHovering} />
    {/if}

    <!-- Subtle drop overlay when dragging a file over an open project -->
    {#if isDragHovering && appStore.activeProject}
      <div
        class="pointer-events-none fixed inset-4 top-14 z-30 rounded-[24px] border-2 border-dashed border-[#A8C7FA]/55 bg-[#090D14]/75 flex items-center justify-center"
      >
        <span class="font-display text-[17px] text-[#A8C7FA]">
          один файл запускается, несколько добавляются в список
        </span>
      </div>
    {/if}
  </main>

  <!-- Floating non-blocking pipeline status pill (handles primary transcription + multi-pass) -->
  <StatusPill />

  <!-- Quiet drawers & modals -->
  <ProjectsDrawer />
  <SettingsModal />
  <VocabularyModal />

  <!-- Soft transient toast -->
  {#if appStore.toast}
    <div class="fixed top-14 right-5 z-50 max-w-[min(420px,90vw)]">
      <div
        class="glass-floating rounded-full px-4 py-2 text-[12.5px] flex items-center gap-2.5"
        class:text-[#81C995]={appStore.toast.tone === "success"}
        class:text-[#F28B82]={appStore.toast.tone === "error"}
        class:text-[#E8EAED]={appStore.toast.tone === "info"}
      >
        <span
          class="h-2 w-2 rounded-full shrink-0"
          class:bg-[#81C995]={appStore.toast.tone === "success"}
          class:bg-[#F28B82]={appStore.toast.tone === "error"}
          class:bg-[#A8C7FA]={appStore.toast.tone === "info"}
        ></span>
        <span class="leading-snug">{appStore.toast.text}</span>
      </div>
    </div>
  {/if}
</div>
