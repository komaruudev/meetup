<script lang="ts">
  import { tick } from "svelte";
  import { checkProjectRecording, mediaAssetUrl } from "../api";
  import { formatBookmarkTime, formatTimestamp, mediaExtension, parseTimestampToMs, speakerTheme } from "../format";
  import { forgetPlaybackProgress, readPlaybackProgress, recordPlaybackProgress } from "../playback-progress";
  import { appStore } from "../state.svelte";
  import { createSegmentLookup } from "../transcript-time-index";

  let videoEl = $state<HTMLVideoElement | null>(null);
  let metadataVideo = $state.raw<HTMLVideoElement | null>(null);
  let mediaReady = $derived(videoEl !== null && metadataVideo === videoEl && isCurrentVideo(videoEl));
  let volume = $state(1);
  let muted = $state(false);
  let isAudioOnlyExt = $state(false);
  let hasVisualTrack = $state(true);
  let mediaLoadFailed = $state(false);
  let pickingRecording = $state(false);
  let retranscribeFor = $state<string | null>(null);
  let retranscribeOpen = $derived(retranscribeFor !== null && retranscribeFor === appStore.activeProject?.summary.id);
  let mediaErrorCode = $state<number | null>(null);
  let recordingCheck = $state<"found" | "unavailable" | "error" | null>(null);
  let checkingRecording = $state(false);
  let mediaRevision = $state(0);
  let savedPosition = $state<number | null>(null);
  let forgettingPosition = $state(false);
  let resumeDismissed = $state(false);
  let latestSample: { key: string; projectId: string; positionMs: number } | null = null;
  let lastSavedSample: { key: string; at: number; positionMs: number } | null = null;
  let jumpProjectId = $state<string | null>(null);
  let jumpText = $state("");
  let jumpError = $state("");
  let jumpInput = $state<HTMLInputElement | null>(null);
  let jumpButton = $state<HTMLButtonElement | null>(null);
  let canJump = $derived(
    mediaReady && !mediaLoadFailed &&
    Number.isFinite(appStore.durationMs) && appStore.durationMs > 0,
  );

  let titleEditor = $state.raw<{ projectId: string } | null>(null);
  let titleDraft = $state("");
  let titleInput = $state<HTMLInputElement | null>(null);
  let editingTitle = $derived(titleEditor !== null && titleEditor.projectId === appStore.activeProject?.summary.id);
  let savingTitle = $derived(appStore.projectTitlesSaving.has(appStore.activeProject?.summary.id ?? ""));

  // Inline speaker rename directly from the left speaker strip
  let speakerRename = $state.raw<{ projectId: string; speakerId: number } | null>(null);
  let renamingSpeakerId = $derived(
    speakerRename && speakerRename.projectId === appStore.activeProject?.summary.id
      ? speakerRename.speakerId
      : null,
  );
  let speakerDraft = $state("");

  // Timeline hover preview state
  let hoverRatio = $state<number | null>(null);

  const speeds = [0.75, 1, 1.25, 1.5, 2];
  const waveHeights = [26, 44, 62, 38, 78, 52, 88, 64, 96, 58, 80, 42, 66, 36, 50, 30, 46];

  let mediaSrc = $derived(
    appStore.activeProject ? mediaAssetUrl(appStore.activeProject.summary.mediaPath) : "",
  );

  let mediaKey = $derived(JSON.stringify([appStore.activeProject?.summary.id, mediaSrc, mediaRevision]));

  let referenceOrigin = $derived(
    appStore.referenceOrigin?.projectId === appStore.activeProject?.summary.id ? appStore.referenceOrigin : null,
  );

  let activeLoop = $derived(
    appStore.segmentLoop?.projectId === appStore.activeProject?.summary.id
      ? appStore.segmentLoop
      : null,
  );

  let canResume = $derived(
    mediaReady && !mediaLoadFailed && !resumeDismissed && !appStore.isPlaying &&
    appStore.currentTimeMs === 0 && appStore.seekRequestMs === null && activeLoop === null &&
    savedPosition !== null && savedPosition >= 5000 && savedPosition < appStore.durationMs - 1000,
  );

  $effect(() => {
    const id = appStore.activeProject?.summary.id;
    const source = mediaKey;
    if (!videoEl) return;
    recordingCheck = null;
    checkingRecording = false;
    latestSample = null;
    lastSavedSample = null;
    savedPosition = null;
    forgettingPosition = false;
    resumeDismissed = false;
    if (!id) return;
    let active = true;
    void readPlaybackProgress(id).then((position) => {
      if (active && source === mediaKey && Number.isSafeInteger(position)) savedPosition = position;
    }).catch(() => undefined);
    return () => { active = false; };
  });

  async function forgetSavedPosition() {
    const element = videoEl;
    const project = appStore.activeProject?.summary.id;
    if (!element || !project || !canResume || forgettingPosition) return;
    forgettingPosition = true;
    try {
      await forgetPlaybackProgress(project);
      if (isCurrentVideo(element)) {
        savedPosition = null;
        resumeDismissed = true;
      }
    } catch {
      if (isCurrentVideo(element)) appStore.showToast("не удалось удалить сохранённую позицию", "error");
    } finally {
      if (isCurrentVideo(element)) forgettingPosition = false;
    }
  }

  function resumePlayback() {
    if (!canResume || forgettingPosition || savedPosition === null) return;
    resumeDismissed = true;
    appStore.requestSeek(savedPosition);
  }

  function isCurrentVideo(element: HTMLVideoElement): boolean {
    return videoEl === element && element.dataset.mediaKey === mediaKey;
  }

  let fileExtBadge = $derived.by(() => {
    const ext = mediaExtension(appStore.activeProject?.summary.mediaPath ?? "");
    return ext ? ext.toUpperCase() : "MEDIA";
  });

  let showGlassPlaceholder = $derived(isAudioOnlyExt || !hasVisualTrack || mediaLoadFailed);

  let effectiveDurationMs = $derived(
    Math.max(appStore.durationMs, appStore.activeProject?.summary.durationMs ?? 0, 1),
  );

  let progressPct = $derived(
    Math.min(100, Math.max(0, (appStore.currentTimeMs / effectiveDurationMs) * 100)),
  );

  let hoverTimeMs = $derived(
    hoverRatio === null ? null : Math.round(hoverRatio * effectiveDurationMs),
  );

  let timelineSegments = $derived(appStore.activeProject?.segments ?? []);
  let findTimelineSegment = $derived(createSegmentLookup(timelineSegments));
  let hoverSpeakerLabel = $derived.by(() => {
    if (hoverTimeMs === null) return null;
    const index = findTimelineSegment(hoverTimeMs);
    if (index < 0) return null;
    const seg = timelineSegments[index];
    return appStore.speakerNameMap.get(seg.speakerId) ?? `спикер ${seg.speakerId}`;
  });

  // Reset media display flags whenever active project path changes
  $effect(() => {
    const path = appStore.activeProject?.summary.mediaPath.toLowerCase() ?? "";
    isAudioOnlyExt = /\.(mp3|wav|m4a|flac|ogg|opus)$/.test(path);
    hasVisualTrack = !isAudioOnlyExt;
    mediaLoadFailed = false;
    appStore.isPlaying = false;
    speakerRename = null;
  });

  $effect(() => {
    if (!canJump || jumpProjectId !== appStore.activeProject?.summary.id) {
      jumpProjectId = null;
    }
  });

  async function toggleJump() {
    if (jumpProjectId !== null) {
      closeJump();
      return;
    }
    const id = appStore.activeProject?.summary.id;
    if (!id || !canJump) return;
    jumpText = formatTimestamp(appStore.currentTimeMs);
    jumpError = "";
    jumpProjectId = id;
    await tick();
    if (jumpProjectId === id) {
      jumpInput?.focus();
      jumpInput?.select();
    }
  }

  function closeJump() {
    jumpProjectId = null;
    jumpButton?.focus();
  }

  async function copyPlaybackTimestamp() {
    const element = videoEl;
    if (!element || !canJump || !isCurrentVideo(element)) return;
    const positionMs = Math.round(element.currentTime * 1000);
    if (!Number.isSafeInteger(positionMs) || positionMs < 0) return;
    const timestamp = formatBookmarkTime(positionMs);
    try {
      await navigator.clipboard.writeText(timestamp);
      if (isCurrentVideo(element)) appStore.showToast("таймкод скопирован", "success");
    } catch {
      if (isCurrentVideo(element)) appStore.showToast("не удалось скопировать таймкод", "error");
    }
  }

  function submitJump(event: SubmitEvent) {
    event.preventDefault();
    if (!canJump || jumpProjectId !== appStore.activeProject?.summary.id) return;
    const targetMs = parseTimestampToMs(jumpText);
    if (targetMs === null) {
      jumpError = "введите таймкод, например 01:23, 01:23.456 или 01:02:03";
    } else if (targetMs > appStore.durationMs) {
      jumpError = "таймкод за пределами записи";
    } else {
      appStore.requestSeek(targetMs);
      closeJump();
    }
  }

  // React to seek requests from transcript or AI summary clickable timestamps
  $effect(() => {
    const targetMs = appStore.seekRequestMs;
    if (targetMs !== null && videoEl && mediaReady) {
      latestSample = null;
      videoEl.currentTime = targetMs / 1000;
      appStore.clearSeekRequest();
    }
  });

  // Reapply playback preferences to a newly mounted media element.
  $effect(() => {
    if (videoEl) {
      videoEl.playbackRate = appStore.playbackRate;
      videoEl.volume = volume;
      videoEl.muted = muted;
    }
  });

  function togglePlay() {
    const element = videoEl;
    if (!element || !isCurrentVideo(element) || mediaLoadFailed) return;
    if (element.paused) {
      void element.play().catch((error: unknown) => {
        if (error instanceof DOMException && error.name === "AbortError") return;
        handleMediaError(element);
      });
    } else {
      element.pause();
    }
  }

  function handlePlaybackKey(event: KeyboardEvent) {
    if (
      !mediaReady || mediaLoadFailed || event.defaultPrevented || event.isComposing ||
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
    ) return;
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    if (!event.repeat) skipSeconds(event.key === "ArrowLeft" ? -5 : 5);
  }

  function skipSeconds(deltaSec: number) {
    if (!videoEl || !mediaReady) return;
    const maxSec = Number.isFinite(videoEl.duration) && videoEl.duration > 0
      ? videoEl.duration
      : effectiveDurationMs / 1000;
    const next = Math.max(0, Math.min(maxSec, videoEl.currentTime + deltaSec));
    appStore.requestSeek(Math.round(next * 1000));
  }

  function handleTimelineClick(ev: MouseEvent) {
    const target = ev.currentTarget as HTMLDivElement;
    const rect = target.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width));
    appStore.requestSeek(Math.round(ratio * effectiveDurationMs));
  }

  function handleTimelineMove(ev: MouseEvent) {
    const target = ev.currentTarget as HTMLDivElement;
    const rect = target.getBoundingClientRect();
    hoverRatio = Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width));
  }

  function handleTimeUpdate(element: HTMLVideoElement) {
    if (!isCurrentVideo(element) || !mediaReady || appStore.seekRequestMs !== null) return;
    const timeMs = Math.round(element.currentTime * 1000);
    if (activeLoop && !element.paused && timeMs >= activeLoop.endMs) {
      element.currentTime = activeLoop.startMs / 1000;
      appStore.currentTimeMs = activeLoop.startMs;
    } else {
      appStore.currentTimeMs = timeMs;
      if (!element.paused && !element.seeking && !activeLoop) samplePosition(timeMs);
    }
  }

  function samplePosition(positionMs: number) {
    const id = appStore.activeProject?.summary.id;
    if (!id || !Number.isSafeInteger(positionMs) || positionMs < 5000 ||
        positionMs >= appStore.durationMs - 1000) return;
    latestSample = { key: mediaKey, projectId: id, positionMs };
    const previous = lastSavedSample;
    if (!previous || previous.key !== mediaKey || performance.now() - previous.at >= 5000) {
      flushSample();
    }
  }

  function flushSample() {
    const sample = latestSample;
    if (!sample || sample.key !== mediaKey || activeLoop) return;
    if (lastSavedSample?.key === sample.key && lastSavedSample.positionMs === sample.positionMs) return;
    recordPlaybackProgress(sample.projectId, sample.positionMs);
    lastSavedSample = { key: sample.key, at: performance.now(), positionMs: sample.positionMs };
  }

  function handleEnded(element: HTMLVideoElement) {
    if (!isCurrentVideo(element)) return;
    appStore.isPlaying = false;
    const loop = activeLoop;
    if (!loop) {
      if (latestSample?.key === mediaKey && appStore.seekRequestMs === null) {
        recordPlaybackProgress(latestSample.projectId, 0);
        latestSample = null;
        lastSavedSample = null;
        savedPosition = null;
      }
      return;
    }
    if (!mediaReady || appStore.seekRequestMs !== null) return;
    if (loop.startMs >= element.duration * 1000) {
      appStore.clearSegmentLoop();
      return;
    }

    element.currentTime = loop.startMs / 1000;
    appStore.currentTimeMs = loop.startMs;
    void element.play().catch((error: unknown) => {
      if (!isCurrentVideo(element) || activeLoop !== loop) return;
      if (error instanceof DOMException && error.name === "AbortError") return;
      appStore.clearSegmentLoop();
      appStore.showToast("не удалось продолжить повтор", "error");
    });
  }

  function handleLoadedMetadata(element: HTMLVideoElement) {
    if (!isCurrentVideo(element)) return;
    metadataVideo = element;
    if (Number.isFinite(element.duration) && element.duration > 0) {
      appStore.durationMs = Math.round(element.duration * 1000);
    }
    if (!isAudioOnlyExt && element.videoWidth === 0) {
      hasVisualTrack = false;
    } else if (element.videoWidth > 0) {
      hasVisualTrack = true;
    }
  }

  function mediaErrorHint(code: number | null): string {
    switch (code) {
      case 1: return "загрузка записи прервана";
      case 2: return "не удалось прочитать запись";
      case 3: return "плеер не смог декодировать запись";
      case 4: return "источник недоступен или формат не поддерживается плеером";
      default: return "плеер не смог открыть запись";
    }
  }

  async function checkRecording() {
    const element = videoEl;
    const project = appStore.activeProject?.summary;
    if (!element || !project || !mediaLoadFailed || checkingRecording) return;
    checkingRecording = true;
    recordingCheck = null;
    try {
      const result = await checkProjectRecording(project.id, project.mediaPath);
      if (isCurrentVideo(element) && mediaLoadFailed && result !== null) {
        recordingCheck = result ? "found" : "unavailable";
      }
    } catch {
      if (isCurrentVideo(element) && mediaLoadFailed) recordingCheck = "error";
    } finally {
      if (isCurrentVideo(element)) checkingRecording = false;
    }
  }

  function retryRecording() {
    if (!mediaLoadFailed) return;
    const position = appStore.currentTimeMs;
    appStore.isPlaying = false;
    mediaLoadFailed = false;
    mediaErrorCode = null;
    mediaRevision += 1;
    if (Number.isFinite(position) && position > 0) appStore.requestSeek(position);
  }

  async function pickRelocatedRecording() {
    const project = appStore.activeProject?.summary;
    if (!project || pickingRecording || appStore.pipeline.active) return;
    const { id, mediaPath } = project;
    pickingRecording = true;
    try {
      const restored = await appStore.pickRelocatedRecording(id, mediaPath);
      const current = appStore.activeProject?.summary;
      if (restored && current?.id === id && current.mediaPath === mediaPath) {
        mediaLoadFailed = false;
        mediaErrorCode = null;
        mediaRevision += 1;
      }
    } finally {
      pickingRecording = false;
    }
  }

  function handleMediaError(element: HTMLVideoElement) {
    if (!isCurrentVideo(element)) return;
    metadataVideo = null;
    mediaErrorCode = element.error?.code ?? null;
    appStore.clearSegmentLoop();
    mediaLoadFailed = true;
    appStore.isPlaying = false;
  }

  function handlePlaybackState(element: HTMLVideoElement, playing: boolean) {
    if (!isCurrentVideo(element)) return;
    appStore.isPlaying = playing;
    if (playing) resumeDismissed = true;
    else if (!element.seeking && appStore.seekRequestMs === null) flushSample();
  }

  function handleVolumeInput(ev: Event) {
    const val = Number((ev.currentTarget as HTMLInputElement).value);
    volume = val;
    muted = val === 0;
  }

  function toggleMute() {
    muted = !muted;
    if (!muted && volume === 0) volume = 0.8;
  }

  $effect.pre(() => {
    if (titleEditor && !editingTitle) titleEditor = null;
  });

  async function startEditTitle() {
    const project = appStore.activeProject?.summary;
    if (!project || savingTitle) return;
    const editor = { projectId: project.id };
    titleDraft = project.title;
    titleEditor = editor;
    await tick();
    if (titleEditor === editor && editingTitle) {
      titleInput?.focus();
      titleInput?.select();
    }
  }

  async function commitTitle() {
    const editor = titleEditor;
    titleEditor = null;
    const project = appStore.activeProject?.summary;
    const title = titleDraft.trim();
    if (!editor || !project || project.id !== editor.projectId || !title || title === project.title) return;
    await appStore.updateProjectTitle(editor.projectId, title);
  }

  function startRenameSpeaker(speakerId: number) {
    const id = appStore.activeProject?.summary.id;
    if (!id) return;
    speakerRename = { projectId: id, speakerId };
    speakerDraft = appStore.speakerNameMap.get(speakerId) ?? `спикер ${speakerId}`;
  }

  async function commitSpeakerRename() {
    const rename = speakerRename;
    speakerRename = null;
    if (!rename || rename.projectId !== appStore.activeProject?.summary.id) return;
    await appStore.updateSpeakerName(rename.projectId, rename.speakerId, speakerDraft);
  }

  $effect.pre(() => {
    if (retranscribeFor !== null && !retranscribeOpen) retranscribeFor = null;
  });

  async function handleRetranscribe(asNew: boolean) {
    const source = appStore.activeProject?.summary;
    if (!source || retranscribeFor !== source.id || appStore.pipeline.active) return;
    const { id, mediaPath, title } = source;
    retranscribeFor = null;
    if (asNew) {
      const base = [...title.replace(/[\u0000-\u001f\u007f]/g, " ")].slice(0, 120).join("").trim();
      await appStore.startMediaTranscription(mediaPath, undefined, `${base || "запись"} (новая расшифровка)`);
    } else {
      await appStore.startMediaTranscription(mediaPath, id);
    }
  }
</script>

{#if appStore.activeProject}
  <section class="flex flex-col gap-3.5 min-w-0 pb-20">
    <!-- Zero-copy hardware-accelerated 16:9 media stage (GPU-safe: no backdrop-blur stacked over video) -->
    <div class="glass-panel-lite rounded-[24px] p-3 flex flex-col gap-3">
      <div
        class="relative aspect-video w-full overflow-hidden rounded-[18px] bg-[#06090F] border border-white/[0.07]"
      >
        {#key mediaKey}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video
            bind:this={videoEl}
            src={mediaSrc}
            data-media-key={mediaKey}
            preload="metadata"
            playsinline
            onclick={togglePlay}
            ontimeupdate={(event) => handleTimeUpdate(event.currentTarget)}
            onloadedmetadata={(event) => handleLoadedMetadata(event.currentTarget)}
            onerror={(event) => {
              if (event.currentTarget instanceof HTMLVideoElement) handleMediaError(event.currentTarget);
            }}
            onplay={(event) => handlePlaybackState(event.currentTarget, true)}
            onpause={(event) => handlePlaybackState(event.currentTarget, false)}
            onended={(event) => handleEnded(event.currentTarget)}
            class="h-full w-full object-contain cursor-pointer"
            class:opacity-0={showGlassPlaceholder}
          ></video>
        {/key}

        <!-- Calm frosted audio-waveform placeholder for audio-only or unrendered video codecs -->
        {#if showGlassPlaceholder}
          <button
            type="button"
            onclick={togglePlay}
            class="absolute inset-0 flex flex-col items-center justify-center gap-4 px-6 text-center cursor-pointer"
            style="background: radial-gradient(360px 200px at 50% 44%, rgba(168, 199, 250, 0.11), rgba(8, 12, 20, 0.92) 75%);"
          >
            <!-- Geometric breathing waveform bars -->
            <div class="flex items-center justify-center gap-1.5 h-16" aria-hidden="true">
              {#each waveHeights as h, idx (idx)}
                <span
                  class={`w-1 rounded-full bg-[#A8C7FA]/75 calm-transition ${
                    appStore.isPlaying ? "wave-bar-active" : "opacity-55"
                  }`}
                  style={`height: ${Math.round(h * 0.56)}px; animation-delay: ${idx * 75}ms;`}
                ></span>
              {/each}
            </div>

            <div class="flex flex-col items-center gap-1.5">
              <div class="flex items-center gap-2">
                <span class="font-mono-tabular text-[10.5px] rounded-full bg-white/[0.08] border border-white/[0.12] px-2.5 py-0.5 text-[#A8C7FA]">
                  {fileExtBadge}
                </span>
                <span class="text-[13px] text-[#E8EAED]">
                  {#if mediaLoadFailed}
                    кодек не воспроизводится в окне
                  {:else if isAudioOnlyExt}
                    аудиозапись митапа
                  {:else}
                    аудиодорожка без видеопотока
                  {/if}
                </span>
              </div>

              <p class="text-[11.5px] text-[#9AA0A6] max-w-[38ch]">
                {#if mediaLoadFailed}
                  ffmpeg обрабатывает файл напрямую — расшифровка и саммари доступны полностью
                {:else}
                  нажмите здесь или на кнопку ниже для воспроизведения
                {/if}
              </p>
            </div>
          </button>
        {/if}
      </div>

      {#if mediaLoadFailed}
        <div class="flex flex-col gap-2 rounded-[16px] border border-white/[0.08] px-3 py-2 text-[12px]">
          <p class="text-[#E8EAED]">{mediaErrorHint(mediaErrorCode)}</p>
          <p class="text-[#9AA0A6]">если запись была перемещена, выберите тот же файл</p>
          <div class="flex flex-wrap gap-1.5">
            <button type="button" onclick={retryRecording} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer">повторить загрузку</button>
            <button
              type="button"
              onclick={checkRecording}
              disabled={checkingRecording}
              class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-40"
            >проверить файл</button>
            <button
              type="button"
              onclick={pickRelocatedRecording}
              disabled={pickingRecording || appStore.pipeline.active}
              class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-40"
            >указать файл записи</button>
          </div>
          {#if recordingCheck}
            <p role="status" class="text-[#9AA0A6]">
              {#if recordingCheck === "found"}
                локальный файл найден, но воспроизведение не подтверждено
              {:else if recordingCheck === "unavailable"}
                файл недоступен для проверки или его формат не поддерживается
              {:else}
                не удалось проверить файл
              {/if}
            </p>
          {/if}
        </div>
      {/if}

      <!-- Cleaner speaker timeline scrubber with hover timestamp preview -->
      <div class="px-1 flex flex-col gap-2">
        <div class="relative">
          {#if hoverRatio !== null && hoverTimeMs !== null}
            <div
              class="pointer-events-none absolute -top-8 -translate-x-1/2 z-10 rounded-full bg-[#141A27]/95 border border-white/15 px-2.5 py-0.5 flex items-center gap-1.5 shadow-lg whitespace-nowrap"
              style="left: {Math.min(92, Math.max(8, hoverRatio * 100))}%;"
            >
              <span class="font-mono-tabular text-[11px] text-[#E8EAED]">
                {formatTimestamp(hoverTimeMs)}
              </span>
              {#if hoverSpeakerLabel}
                <span class="text-[10.5px] text-[#9AA0A6] max-w-[110px] truncate">
                  · {hoverSpeakerLabel}
                </span>
              {/if}
            </div>
          {/if}

          <div
            role="slider"
            tabindex="0"
            aria-label="временная шкала"
            aria-valuemin={0}
            aria-valuemax={effectiveDurationMs}
            aria-valuenow={appStore.currentTimeMs}
            onclick={handleTimelineClick}
            onmousemove={handleTimelineMove}
            onmouseleave={() => (hoverRatio = null)}
            onkeydown={(e) => {
              if (e.key === "ArrowLeft") skipSeconds(-5);
              if (e.key === "ArrowRight") skipSeconds(5);
            }}
            class="group py-2 cursor-pointer outline-none"
          >
            <div class="relative h-1.5 group-hover:h-2 w-full rounded-full bg-white/[0.09] overflow-hidden calm-transition">
              <!-- Speaker segments -->
              {#each appStore.activeProject.segments as seg (seg.id)}
                {@const left = Math.min(100, (seg.startMs / effectiveDurationMs) * 100)}
                {@const width = Math.max(0.35, ((seg.endMs - seg.startMs) / effectiveDurationMs) * 100)}
                {@const theme = speakerTheme(seg.speakerId)}
                <div
                  class="absolute top-0 bottom-0 opacity-60 group-hover:opacity-85 calm-transition"
                  style="left: {left}%; width: {width}%; background-color: {theme.dot};"
                ></div>
              {/each}

              <!-- Played subtle veil -->
              <div
                class="absolute top-0 bottom-0 left-0 bg-white/18 pointer-events-none"
                style="width: {progressPct}%"
              ></div>
            </div>

            <!-- Playhead indicator -->
            <div
              class="pointer-events-none absolute top-1/2 -translate-y-1/2 -translate-x-1/2 h-3 w-3 rounded-full bg-[#E8EAED] border-2 border-[#090D14] shadow opacity-85 group-hover:opacity-100 group-hover:scale-110 calm-transition"
              style="left: {progressPct}%;"
            ></div>
          </div>
        </div>

        <!-- Floating frosted playback pill -->
        <div class="rounded-full bg-white/[0.05] border border-white/[0.11] px-2.5 py-1.5 flex items-center justify-between gap-2 shadow-[inset_0_1px_0_rgba(255,255,255,0.09)]">
          <div class="flex items-center gap-1">
            <button
              type="button"
              onclick={() => skipSeconds(-5)}
              disabled={mediaLoadFailed}
              title="назад 5 сек"
              class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] disabled:opacity-35 calm-transition cursor-pointer"
            >
              <span class="font-mono-tabular text-[11px]">-5</span>
            </button>

            <button
              type="button"
              onclick={togglePlay}
              onkeydown={handlePlaybackKey}
              disabled={mediaLoadFailed}
              aria-keyshortcuts="ArrowLeft ArrowRight"
              aria-describedby="player-keyboard-help"
              title="стрелки ← → перематывают на 5 секунд"
              aria-label={appStore.isPlaying ? "пауза" : "воспроизвести"}
              class="glass-btn-primary h-8 w-8 rounded-full flex items-center justify-center disabled:opacity-40 cursor-pointer"
            >
              {#if appStore.isPlaying}
                <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="currentColor">
                  <rect x="3.8" y="3" width="2.8" height="10" rx="1" />
                  <rect x="9.4" y="3" width="2.8" height="10" rx="1" />
                </svg>
              {:else}
                <svg class="h-3.5 w-3.5 ml-0.5" viewBox="0 0 16 16" fill="currentColor">
                  <path d="M4.5 3.1l8.3 4.9-8.3 4.9V3.1z" />
                </svg>
              {/if}
            </button>

            <span id="player-keyboard-help" class="sr-only">
              пробел или Enter включают воспроизведение или паузу, стрелки влево и вправо перематывают на 5 секунд
            </span>
            <button
              type="button"
              onclick={() => skipSeconds(5)}
              disabled={mediaLoadFailed}
              title="вперёд 5 сек"
              class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] disabled:opacity-35 calm-transition cursor-pointer"
            >
              <span class="font-mono-tabular text-[11px]">+5</span>
            </button>
          </div>

          <div class="font-mono-tabular text-[12px] text-[#E8EAED] flex items-center gap-1.5">
            <button
              type="button"
              bind:this={jumpButton}
              onclick={toggleJump}
              disabled={!canJump}
              aria-label={`перейти к таймкоду, сейчас ${formatTimestamp(appStore.currentTimeMs)}`}
              aria-expanded={jumpProjectId !== null}
              aria-controls={jumpProjectId !== null ? "player-time-jump" : undefined}
              class="rounded-full px-1.5 py-0.5 hover:bg-white/[0.09] hover:text-[#A8C7FA] disabled:opacity-50 cursor-pointer"
            >{formatTimestamp(appStore.currentTimeMs)}</button>
            <span class="text-[#9AA0A6]/50">/</span>
            <span class="text-[#9AA0A6]">{formatTimestamp(effectiveDurationMs)}</span>
          </div>

          <div class="flex items-center gap-1.5">
            <select
              bind:value={appStore.playbackRate}
              aria-label="скорость воспроизведения"
              class="font-mono-tabular text-[11px] rounded-full px-2 py-1 bg-white/[0.06] border border-white/[0.08] hover:bg-white/[0.11] text-[#E8EAED] [color-scheme:dark] calm-transition cursor-pointer"
            >
              {#each speeds as speed (speed)}
                <option value={speed}>{String(speed).replace(".", ",")}×</option>
              {/each}
            </select>

            <button
              type="button"
              onclick={toggleMute}
              aria-label={muted ? "включить звук" : "выключить звук"}
              class="hidden xl:flex h-7 w-7 rounded-full items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08] calm-transition cursor-pointer"
            >
              {#if muted || volume === 0}
                <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                  <path d="M3 6.2h2.6L9 3.5v9L5.6 9.8H3V6.2z" stroke-linejoin="round" />
                  <path d="M11.5 6.2l3 3.6M14.5 6.2l-3 3.6" stroke-linecap="round" />
                </svg>
              {:else}
                <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                  <path d="M3 6.2h2.6L9 3.5v9L5.6 9.8H3V6.2z" stroke-linejoin="round" />
                  <path d="M11.5 5.6a3.4 3.4 0 010 4.8" stroke-linecap="round" />
                </svg>
              {/if}
            </button>

            <input
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={muted ? 0 : volume}
              oninput={handleVolumeInput}
              aria-label="громкость"
              class="calm-slider w-14 hidden xl:block"
            />
          </div>
        </div>
        {#if canResume && savedPosition !== null}
          <div class="flex flex-wrap items-center gap-1.5">
            <button type="button" onclick={resumePlayback} disabled={forgettingPosition} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-40">
              продолжить с <span class="font-mono-tabular">{formatTimestamp(savedPosition)}</span>
            </button>
            <button type="button" onclick={forgetSavedPosition} disabled={forgettingPosition} class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#9AA0A6] cursor-pointer disabled:opacity-40">
              забыть позицию
            </button>
          </div>
        {/if}
        {#if referenceOrigin}
          <button
            type="button"
            onclick={() => appStore.returnToReferenceOrigin()}
            disabled={!mediaReady || mediaLoadFailed}
            class="glass-btn-tonal self-start rounded-full px-3 py-1 text-[12px] cursor-pointer disabled:opacity-40"
          >
            вернуться к <span class="font-mono-tabular">{formatTimestamp(referenceOrigin.positionMs)}</span>
          </button>
        {/if}
        {#if activeLoop}
          <div class="flex flex-wrap items-center justify-between gap-1.5 px-2 text-[12px] text-[#A8C7FA]">
            <span>повтор реплики <span class="font-mono-tabular">{formatTimestamp(activeLoop.startMs)}–{formatTimestamp(activeLoop.endMs)}</span></span>
            <button type="button" onclick={() => appStore.clearSegmentLoop()} class="glass-btn-tonal rounded-full px-2.5 py-0.5 cursor-pointer">выключить повтор</button>
          </div>
        {/if}
        {#if jumpProjectId !== null}
          <form id="player-time-jump" onsubmit={submitJump} class="flex flex-wrap items-center gap-2 px-1">
            <input
              type="text"
              bind:this={jumpInput}
              bind:value={jumpText}
              oninput={() => (jumpError = "")}
              onkeydown={(event) => {
                if (event.key === "Escape" && !event.isComposing) {
                  event.stopPropagation();
                  closeJump();
                }
              }}
              placeholder="01:23"
              aria-label="таймкод записи"
              aria-invalid={jumpError.length > 0}
              aria-describedby={jumpError ? "player-time-jump-error" : undefined}
              class="glass-input w-28 rounded-full px-2.5 py-1 font-mono-tabular text-[12px]"
            />
            <button type="submit" class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer">
              перейти
            </button>
            <button type="button" onclick={copyPlaybackTimestamp} class="glass-btn-tonal rounded-full px-3 py-1 text-[12px] cursor-pointer">
              копировать текущее время
            </button>
            {#if jumpError}
              <span id="player-time-jump-error" role="status" class="text-[12px] text-[#F28B82]">{jumpError}</span>
            {/if}
          </form>
        {/if}
      </div>
    </div>

    <!-- Clean unified project meta & speakers card (flat hairlines, zero nested boxes) -->
    <div class="glass-panel-lite rounded-[24px] p-4 flex flex-col gap-3">
      <div class="flex items-start justify-between gap-3">
        <div class="min-w-0 flex-1">
          {#if editingTitle}
            <input
              type="text"
              bind:this={titleInput}
              bind:value={titleDraft}
              aria-label="название проекта"
              onblur={commitTitle}
              onkeydown={(e) => {
                if (e.isComposing) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  void commitTitle();
                }
                if (e.key === "Escape") {
                  e.stopPropagation();
                  titleEditor = null;
                }
              }}
              class="glass-input w-full rounded-[12px] px-3 py-1.5 text-[14px]"
            />
          {:else}
            <button
              type="button"
              onclick={startEditTitle}
              disabled={savingTitle}
              title="переименовать митап"
              class="group text-left text-[15px] font-medium text-[#E8EAED] hover:text-[#A8C7FA] calm-transition flex items-center gap-2 max-w-full cursor-pointer"
            >
              <span class="truncate">{appStore.activeProject.summary.title}</span>
              <svg
                class="h-3.5 w-3.5 text-[#9AA0A6] opacity-0 group-hover:opacity-100 calm-transition shrink-0"
                viewBox="0 0 16 16"
                fill="none"
                stroke="currentColor"
                stroke-width="1.5"
              >
                <path d="M11.2 2.8l2 2L5.5 12.5H3.5v-2l7.7-7.7z" stroke-linejoin="round" />
              </svg>
            </button>
          {/if}

          <div class="mt-2 flex flex-wrap items-center gap-1.5 text-[11px] text-[#9AA0A6]">
            {#if appStore.activeProject.summary.modelName}
              <span class="font-mono-tabular bg-white/[0.06] border border-white/[0.08] rounded-full px-2.5 py-0.5">
                {appStore.activeProject.summary.modelName}
              </span>
            {/if}
            {#if appStore.activeProject.summary.deviceLabel}
              <span class="font-mono-tabular bg-white/[0.06] border border-white/[0.08] rounded-full px-2.5 py-0.5">
                {appStore.activeProject.summary.deviceLabel}
              </span>
            {/if}
            {#if appStore.completedPassCount > 0}
              <span class="font-mono-tabular bg-[#A8C7FA]/10 border border-[#A8C7FA]/25 text-[#A8C7FA] rounded-full px-2.5 py-0.5">
                прогонов: {appStore.completedPassCount}
              </span>
            {/if}
            {#if appStore.activeProject.aiSummary}
              <button
                type="button"
                onclick={() => (appStore.rightPaneView = "summary")}
                class="bg-[#81C995]/12 border border-[#81C995]/28 text-[#81C995] rounded-full px-2.5 py-0.5 hover:bg-[#81C995]/20 calm-transition cursor-pointer"
              >
                саммари готово
              </button>
            {/if}
          </div>
        </div>

        <button
          type="button"
          disabled={appStore.pipeline.active}
          onclick={() => (retranscribeFor = retranscribeOpen ? null : appStore.activeProject?.summary.id ?? null)}
          aria-expanded={retranscribeOpen}
          aria-controls={retranscribeOpen ? "retranscribe-options" : undefined}
          title="повторить основную расшифровку с нуля"
          class="glass-chip rounded-full px-3 py-1.5 text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] disabled:opacity-35 shrink-0 cursor-pointer flex items-center gap-1.5"
        >
          <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
            <path d="M13 8a5 5 0 11-1.4-3.5" stroke-linecap="round" />
            <path d="M13 3.2v2.6h-2.6" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <span>перезапустить</span>
        </button>
      </div>

      {#if retranscribeOpen}
        <div id="retranscribe-options" class="rounded-[14px] border border-white/[0.08] px-3 py-2 text-[12px]">
          <p class="mb-2 text-[#9AA0A6]">новый проект использует тот же файл, исходная расшифровка не меняется</p>
          <div class="flex flex-wrap gap-1.5">
            <button type="button" onclick={() => handleRetranscribe(true)} disabled={appStore.pipeline.active} class="glass-btn-tonal rounded-full px-3 py-1 cursor-pointer disabled:opacity-40">новая расшифровка</button>
            <button type="button" onclick={() => handleRetranscribe(false)} disabled={appStore.pipeline.active} class="glass-chip rounded-full px-3 py-1 cursor-pointer disabled:opacity-40">заменить текст этой записи</button>
          </div>
        </div>
      {/if}

      {#if appStore.activeProject.speakers.length > 0}
        <div class="pt-3 border-t border-white/[0.07] flex flex-col gap-2.5">
          <div class="flex flex-wrap items-center gap-1.5">
            {#each appStore.activeProject.speakers as spk (spk.speakerId)}
              {@const theme = speakerTheme(spk.speakerId)}
              <button
                type="button"
                onclick={() => startRenameSpeaker(spk.speakerId)}
                title="нажмите, чтобы переименовать спикера"
                class="rounded-full px-2.5 py-1 text-[12px] flex items-center gap-1.5 hover:brightness-110 calm-transition cursor-pointer"
                style="background: {theme.bg}; border: 1px solid {theme.border}; color: {theme.text};"
              >
                <span class="h-1.5 w-1.5 rounded-full" style="background: {theme.dot};"></span>
                <span>{spk.displayName}</span>
              </button>
            {/each}
          </div>

          {#if renamingSpeakerId !== null}
            <div class="flex items-center gap-2 pt-1">
              <input
                type="text"
                bind:value={speakerDraft}
                placeholder={`имя для спикера ${renamingSpeakerId}`}
                onkeydown={(e) => {
                  if (e.key === "Enter") void commitSpeakerRename();
                  if (e.key === "Escape") speakerRename = null;
                }}
                class="glass-input flex-1 rounded-full px-3 py-1 text-[12.5px]"
              />
              <button
                type="button"
                onclick={commitSpeakerRename}
                class="glass-btn-primary rounded-full px-3 py-1 text-[12px] font-medium cursor-pointer"
              >
                сохранить
              </button>
              <button
                type="button"
                onclick={() => (speakerRename = null)}
                class="text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] px-1.5 cursor-pointer"
              >
                отмена
              </button>
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </section>
{/if}
