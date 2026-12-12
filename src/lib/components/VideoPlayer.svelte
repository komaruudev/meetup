<script lang="ts">
  import { mediaAssetUrl } from "../api";
  import { formatTimestamp, speakerTheme } from "../format";
  import { appStore } from "../state.svelte";

  let videoEl = $state<HTMLVideoElement | null>(null);
  let volume = $state(1);
  let isAudioOnly = $state(false);
  let editingTitle = $state(false);
  let titleDraft = $state("");

  const speeds = [1, 1.25, 1.5, 2];

  let mediaSrc = $derived(
    appStore.activeProject ? mediaAssetUrl(appStore.activeProject.summary.mediaPath) : "",
  );

  let effectiveDurationMs = $derived(
    Math.max(appStore.durationMs, appStore.activeProject?.summary.durationMs ?? 0, 1),
  );

  let progressPct = $derived(
    Math.min(100, Math.max(0, (appStore.currentTimeMs / effectiveDurationMs) * 100)),
  );

  // Check audio-only extension for calm visual placeholder
  $effect(() => {
    const path = appStore.activeProject?.summary.mediaPath.toLowerCase() ?? "";
    isAudioOnly = /\.(mp3|wav|m4a|flac|ogg|opus)$/.test(path);
  });

  // React to seek requests from transcript word/timestamp clicks
  $effect(() => {
    const targetMs = appStore.seekRequestMs;
    if (targetMs !== null && videoEl) {
      videoEl.currentTime = targetMs / 1000;
      appStore.clearSeekRequest();
    }
  });

  // Keep playbackRate synced
  $effect(() => {
    if (videoEl) {
      videoEl.playbackRate = appStore.playbackRate;
    }
  });

  function togglePlay() {
    if (!videoEl) return;
    if (videoEl.paused) {
      void videoEl.play();
    } else {
      videoEl.pause();
    }
  }

  function skipSeconds(deltaSec: number) {
    if (!videoEl) return;
    const next = Math.max(0, Math.min(videoEl.duration || effectiveDurationMs / 1000, videoEl.currentTime + deltaSec));
    videoEl.currentTime = next;
    appStore.currentTimeMs = Math.round(next * 1000);
  }

  function cycleSpeed() {
    const idx = speeds.indexOf(appStore.playbackRate);
    appStore.playbackRate = speeds[(idx + 1) % speeds.length];
  }

  function handleTimelineClick(ev: MouseEvent) {
    const target = ev.currentTarget as HTMLDivElement;
    const rect = target.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width));
    const ms = Math.round(ratio * effectiveDurationMs);
    appStore.requestSeek(ms);
  }

  function handleTimeUpdate() {
    if (!videoEl) return;
    appStore.currentTimeMs = Math.round(videoEl.currentTime * 1000);
  }

  function handleLoadedMetadata() {
    if (!videoEl) return;
    if (Number.isFinite(videoEl.duration) && videoEl.duration > 0) {
      appStore.durationMs = Math.round(videoEl.duration * 1000);
    }
  }

  function handleVolumeInput(ev: Event) {
    const val = Number((ev.currentTarget as HTMLInputElement).value);
    volume = val;
    if (videoEl) {
      videoEl.volume = val;
    }
  }

  function startEditTitle() {
    if (!appStore.activeProject) return;
    titleDraft = appStore.activeProject.summary.title;
    editingTitle = true;
  }

  async function commitTitle() {
    editingTitle = false;
    if (!appStore.activeProject) return;
    if (titleDraft.trim() && titleDraft.trim() !== appStore.activeProject.summary.title) {
      await appStore.updateProjectTitle(appStore.activeProject.summary.id, titleDraft);
    }
  }

  async function handleRetranscribe() {
    if (!appStore.activeProject || appStore.pipeline.active) return;
    await appStore.startMediaTranscription(
      appStore.activeProject.summary.mediaPath,
      appStore.activeProject.summary.id,
    );
  }
</script>

{#if appStore.activeProject}
  <section class="flex flex-col gap-3.5 min-w-0">
    <!-- Zero-copy hardware-accelerated 16:9 media stage (no heavy backdrop-blur directly over video) -->
    <div class="glass-panel-lite rounded-3xl p-3 flex flex-col gap-3">
      <div class="relative aspect-video w-full overflow-hidden rounded-2xl bg-[#07090E]">
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          bind:this={videoEl}
          src={mediaSrc}
          preload="metadata"
          playsinline
          onclick={togglePlay}
          ontimeupdate={handleTimeUpdate}
          onloadedmetadata={handleLoadedMetadata}
          onplay={() => (appStore.isPlaying = true)}
          onpause={() => (appStore.isPlaying = false)}
          onended={() => (appStore.isPlaying = false)}
          class="h-full w-full object-contain cursor-pointer"
          class:opacity-0={isAudioOnly}
        ></video>

        {#if isAudioOnly}
          <button
            type="button"
            onclick={togglePlay}
            class="absolute inset-0 flex flex-col items-center justify-center gap-2 text-[#9AA0A6] cursor-pointer"
          >
            <div class="h-14 w-14 rounded-2xl bg-white/[0.06] border border-white/10 flex items-center justify-center text-[#A8C7FA]">
              <svg class="h-6 w-6" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
                <path d="M9 18V5l12-2v13" stroke-linecap="round" stroke-linejoin="round" />
                <circle cx="6" cy="18" r="3" />
                <circle cx="18" cy="16" r="3" />
              </svg>
            </div>
            <span class="text-[13px]">аудиозапись митапа</span>
          </button>
        {/if}
      </div>

      <!-- Speaker-colored timeline scrubber -->
      <div class="px-1 flex flex-col gap-2">
        <div
          role="slider"
          tabindex="0"
          aria-label="временная шкала"
          aria-valuemin={0}
          aria-valuemax={effectiveDurationMs}
          aria-valuenow={appStore.currentTimeMs}
          onclick={handleTimelineClick}
          onkeydown={(e) => {
            if (e.key === "ArrowLeft") skipSeconds(-5);
            if (e.key === "ArrowRight") skipSeconds(5);
          }}
          class="relative h-3 w-full rounded-full bg-white/[0.07] overflow-hidden cursor-pointer group"
        >
          <!-- Speaker turn segments rendered proportionally -->
          {#each appStore.activeProject.segments as seg (seg.id)}
            {@const left = Math.min(100, (seg.startMs / effectiveDurationMs) * 100)}
            {@const width = Math.max(0.35, ((seg.endMs - seg.startMs) / effectiveDurationMs) * 100)}
            {@const theme = speakerTheme(seg.speakerId)}
            <div
              class="absolute top-0 bottom-0 opacity-55 group-hover:opacity-80 calm-transition"
              style="left: {left}%; width: {width}%; background-color: {theme.dot};"
            ></div>
          {/each}

          <!-- Soft played progress overlay -->
          <div
            class="absolute top-0 bottom-0 left-0 bg-white/15 pointer-events-none"
            style="width: {progressPct}%"
          ></div>

          <!-- Playhead needle -->
          <div
            class="absolute top-0 bottom-0 w-0.5 bg-[#E8EAED] pointer-events-none"
            style="left: {progressPct}%"
          ></div>
        </div>

        <!-- Floating frosted glass playback pill -->
        <div class="glass-floating rounded-full px-3 py-1.5 flex items-center justify-between gap-2">
          <div class="flex items-center gap-1">
            <button
              type="button"
              onclick={() => skipSeconds(-5)}
              title="назад 5 сек"
              class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
            >
              <span class="font-mono-tabular text-[11px]">-5</span>
            </button>

            <button
              type="button"
              onclick={togglePlay}
              aria-label={appStore.isPlaying ? "пауза" : "воспроизвести"}
              class="h-8 w-8 rounded-full bg-[#A8C7FA] text-[#0B0E14] flex items-center justify-center hover:bg-[#bdd5fc] calm-transition cursor-pointer"
            >
              {#if appStore.isPlaying}
                <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="currentColor">
                  <rect x="3.5" y="3" width="3" height="10" rx="1" />
                  <rect x="9.5" y="3" width="3" height="10" rx="1" />
                </svg>
              {:else}
                <svg class="h-3.5 w-3.5 ml-0.5" viewBox="0 0 16 16" fill="currentColor">
                  <path d="M4.5 3.2l8.2 4.8-8.2 4.8V3.2z" />
                </svg>
              {/if}
            </button>

            <button
              type="button"
              onclick={() => skipSeconds(5)}
              title="вперёд 5 сек"
              class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
            >
              <span class="font-mono-tabular text-[11px]">+5</span>
            </button>
          </div>

          <!-- Tabular time readout -->
          <div class="font-mono-tabular text-[12px] text-[#E8EAED] flex items-center gap-1.5">
            <span>{formatTimestamp(appStore.currentTimeMs)}</span>
            <span class="text-[#9AA0A6]/60">/</span>
            <span class="text-[#9AA0A6]">{formatTimestamp(effectiveDurationMs)}</span>
          </div>

          <div class="flex items-center gap-2">
            <button
              type="button"
              onclick={cycleSpeed}
              title="скорость воспроизведения"
              class="font-mono-tabular text-[11px] rounded-full px-2.5 py-1 bg-white/[0.07] hover:bg-white/[0.12] text-[#E8EAED] calm-transition cursor-pointer"
            >
              {appStore.playbackRate}x
            </button>

            <input
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={volume}
              oninput={handleVolumeInput}
              aria-label="громкость"
              class="calm-slider w-16 hidden xl:block"
            />
          </div>
        </div>
      </div>
    </div>

    <!-- Project info & speaker legend card -->
    <div class="glass-panel rounded-3xl p-4 flex flex-col gap-3">
      <div class="flex items-start justify-between gap-3">
        <div class="min-w-0 flex-1">
          {#if editingTitle}
            <input
              type="text"
              bind:value={titleDraft}
              onblur={commitTitle}
              onkeydown={(e) => {
                if (e.key === "Enter") void commitTitle();
                if (e.key === "Escape") editingTitle = false;
              }}
              class="w-full rounded-xl bg-white/[0.08] border border-[#A8C7FA]/50 px-2.5 py-1 text-[14px] text-[#E8EAED] outline-none"
            />
          {:else}
            <button
              type="button"
              onclick={startEditTitle}
              title="переименовать митап"
              class="text-left text-[15px] font-medium text-[#E8EAED] hover:text-[#A8C7FA] calm-transition truncate block w-full cursor-pointer"
            >
              {appStore.activeProject.summary.title}
            </button>
          {/if}

          <div class="mt-1 flex flex-wrap items-center gap-2 text-[12px] text-[#9AA0A6]">
            {#if appStore.activeProject.summary.modelName}
              <span class="font-mono-tabular text-[11px] bg-white/[0.06] rounded-full px-2 py-0.5">
                {appStore.activeProject.summary.modelName}
              </span>
            {/if}
            {#if appStore.activeProject.summary.deviceLabel}
              <span class="font-mono-tabular text-[11px] bg-white/[0.06] rounded-full px-2 py-0.5">
                {appStore.activeProject.summary.deviceLabel}
              </span>
            {/if}
          </div>
        </div>

        <button
          type="button"
          disabled={appStore.pipeline.active}
          onclick={handleRetranscribe}
          class="glass-chip rounded-full px-3 py-1 text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] disabled:opacity-40 shrink-0 cursor-pointer"
        >
          перезапустить
        </button>
      </div>

      {#if appStore.activeProject.speakers.length > 0}
        <div class="flex flex-wrap gap-1.5 pt-1 border-t border-white/[0.06]">
          {#each appStore.activeProject.speakers as spk (spk.speakerId)}
            {@const theme = speakerTheme(spk.speakerId)}
            <span
              class="rounded-full px-2.5 py-0.5 text-[12px] flex items-center gap-1.5"
              style="background: {theme.bg}; border: 1px solid {theme.border}; color: {theme.text};"
            >
              <span class="h-1.5 w-1.5 rounded-full" style="background: {theme.dot};"></span>
              <span>{spk.displayName}</span>
            </span>
          {/each}
        </div>
      {/if}
    </div>
  </section>
{/if}
