<script lang="ts">
  import { formatTimestamp, speakerTheme } from "../format";
  import { appStore } from "../state.svelte";
  import ExportMenu from "./ExportMenu.svelte";

  const ESTIMATED_ROW_HEIGHT = 112;
  const OVERSCAN = 8;

  let scrollEl = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(640);

  // Inline speaker rename popover state
  let renamingSpeakerId = $state<number | null>(null);
  let speakerDraft = $state("");

  let segments = $derived(appStore.activeProject?.segments ?? []);

  let filteredSegments = $derived.by(() => {
    const q = appStore.searchQuery.trim().toLowerCase();
    if (!q) return segments;
    return segments.filter((seg) => {
      if (seg.text.toLowerCase().includes(q)) return true;
      const spkName = (appStore.speakerNameMap.get(seg.speakerId) ?? `спикер ${seg.speakerId}`).toLowerCase();
      return spkName.includes(q);
    });
  });

  // Active segment index for current video playhead
  let activeIndex = $derived.by(() => {
    const t = appStore.currentTimeMs;
    const list = filteredSegments;
    for (let i = 0; i < list.length; i += 1) {
      if (t >= list[i].startMs && t <= list[i].endMs + 250) {
        return i;
      }
    }
    return -1;
  });

  // Virtualized window indices (active when > 60 segments for effortless 60fps on long meetups)
  let useVirtualization = $derived(filteredSegments.length > 60);

  let startIndex = $derived(
    useVirtualization
      ? Math.max(0, Math.floor(scrollTop / ESTIMATED_ROW_HEIGHT) - OVERSCAN)
      : 0,
  );

  let endIndex = $derived(
    useVirtualization
      ? Math.min(
          filteredSegments.length,
          Math.ceil((scrollTop + viewportHeight) / ESTIMATED_ROW_HEIGHT) + OVERSCAN,
        )
      : filteredSegments.length,
  );

  let visibleSegments = $derived(filteredSegments.slice(startIndex, endIndex));
  let topSpacerPx = $derived(useVirtualization ? startIndex * ESTIMATED_ROW_HEIGHT : 0);
  let bottomSpacerPx = $derived(
    useVirtualization ? Math.max(0, (filteredSegments.length - endIndex) * ESTIMATED_ROW_HEIGHT) : 0,
  );

  // Gentle auto-scroll to active segment during playback
  let lastAutoScrolledIdx = -1;
  $effect(() => {
    if (!appStore.autoScroll || !appStore.isPlaying || activeIndex < 0 || !scrollEl) {
      return;
    }
    if (activeIndex === lastAutoScrolledIdx) return;
    lastAutoScrolledIdx = activeIndex;

    const el = scrollEl.querySelector(`[data-seg-idx="${activeIndex}"]`) as HTMLElement | null;
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "nearest" });
    } else if (useVirtualization) {
      scrollEl.scrollTo({
        top: Math.max(0, activeIndex * ESTIMATED_ROW_HEIGHT - viewportHeight / 3),
        behavior: "smooth",
      });
    }
  });

  function handleScroll(ev: Event) {
    const target = ev.currentTarget as HTMLDivElement;
    scrollTop = target.scrollTop;
    viewportHeight = target.clientHeight;
  }

  function openRename(speakerId: number) {
    renamingSpeakerId = speakerId;
    speakerDraft = appStore.speakerNameMap.get(speakerId) ?? `спикер ${speakerId}`;
  }

  async function saveSpeakerRename() {
    if (renamingSpeakerId === null) return;
    const id = renamingSpeakerId;
    renamingSpeakerId = null;
    await appStore.updateSpeakerName(id, speakerDraft);
  }

  function speakerLabel(speakerId: number): string {
    return appStore.speakerNameMap.get(speakerId) ?? `спикер ${speakerId}`;
  }

  function matchesSearch(wordText: string): boolean {
    const q = appStore.searchQuery.trim().toLowerCase();
    return q.length > 0 && wordText.toLowerCase().includes(q);
  }
</script>

<section class="glass-panel rounded-3xl flex flex-col min-h-0 min-w-0 overflow-hidden">
  <!-- Top toolbar: search, autoscroll toggle, export menu -->
  <div class="flex items-center gap-2.5 px-4 py-3 border-b border-white/[0.07] shrink-0">
    <div class="relative flex-1 min-w-0">
      <svg
        class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-[#9AA0A6]"
        viewBox="0 0 16 16"
        fill="none"
        stroke="currentColor"
        stroke-width="1.6"
      >
        <circle cx="7" cy="7" r="4.5" />
        <path d="M10.5 10.5L13.5 13.5" stroke-linecap="round" />
      </svg>
      <input
        type="text"
        bind:value={appStore.searchQuery}
        placeholder="поиск по расшифровке"
        class="w-full rounded-full bg-white/[0.06] border border-white/10 pl-8 pr-8 py-1.5 text-[13px] text-[#E8EAED] placeholder:text-[#9AA0A6]/75 focus:border-[#A8C7FA]/50 outline-none calm-transition"
      />
      {#if appStore.searchQuery}
        <button
          type="button"
          onclick={() => (appStore.searchQuery = "")}
          aria-label="очистить поиск"
          class="absolute right-2.5 top-1/2 -translate-y-1/2 text-[#9AA0A6] hover:text-[#E8EAED] text-xs cursor-pointer"
        >
          ×
        </button>
      {/if}
    </div>

    <button
      type="button"
      onclick={() => (appStore.autoScroll = !appStore.autoScroll)}
      class={`rounded-full px-3 py-1.5 text-[12px] border calm-transition cursor-pointer whitespace-nowrap ${
        appStore.autoScroll
          ? "bg-[#A8C7FA]/15 border-[#A8C7FA]/35 text-[#A8C7FA]"
          : "bg-white/[0.05] border-white/10 text-[#9AA0A6]"
      }`}
    >
      автоскролл
    </button>

    <ExportMenu />
  </div>

  <!-- Inline speaker rename floating bar when renaming a speaker -->
  {#if renamingSpeakerId !== null}
    <div class="px-4 py-2.5 bg-white/[0.05] border-b border-white/[0.08] flex items-center gap-2.5 shrink-0">
      <span class="text-[12px] text-[#9AA0A6] shrink-0">
        имя для спикера {renamingSpeakerId}
      </span>
      <input
        type="text"
        bind:value={speakerDraft}
        placeholder="например, Алексей"
        onkeydown={(e) => {
          if (e.key === "Enter") void saveSpeakerRename();
          if (e.key === "Escape") renamingSpeakerId = null;
        }}
        class="flex-1 rounded-full bg-white/[0.08] border border-[#A8C7FA]/45 px-3 py-1 text-[13px] text-[#E8EAED] outline-none"
      />
      <button
        type="button"
        onclick={saveSpeakerRename}
        class="rounded-full bg-[#A8C7FA] text-[#0B0E14] px-3.5 py-1 text-[12px] font-medium cursor-pointer"
      >
        сохранить
      </button>
      <button
        type="button"
        onclick={() => (renamingSpeakerId = null)}
        class="text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] px-2 cursor-pointer"
      >
        отмена
      </button>
    </div>
  {/if}

  <!-- Virtualized dialogue stream -->
  <div
    bind:this={scrollEl}
    onscroll={handleScroll}
    class="flex-1 overflow-y-auto px-4 py-4"
  >
    {#if filteredSegments.length === 0}
      <div class="h-full flex flex-col items-center justify-center text-center py-12 px-6">
        {#if appStore.pipeline.active}
          <p class="text-[14px] text-[#E8EAED]">подготавливаем первые реплики</p>
          <p class="text-[12px] text-[#9AA0A6] mt-1 max-w-[38ch]">
            сегменты появятся здесь по мере обработки — можно уже смотреть видео слева
          </p>
        {:else if appStore.searchQuery}
          <p class="text-[14px] text-[#E8EAED]">совпадений не найдено</p>
          <p class="text-[12px] text-[#9AA0A6] mt-1">
            попробуйте изменить запрос или сбросить фильтр
          </p>
        {:else}
          <p class="text-[14px] text-[#9AA0A6]">расшифровка пока пуста</p>
        {/if}
      </div>
    {:else}
      <div style="padding-top: {topSpacerPx}px; padding-bottom: {bottomSpacerPx}px;" class="flex flex-col gap-2.5">
        {#each visibleSegments as seg, offset (seg.id)}
          {@const globalIdx = startIndex + offset}
          {@const isActive = globalIdx === activeIndex}
          {@const theme = speakerTheme(seg.speakerId)}
          <article
            data-seg-idx={globalIdx}
            class={`rounded-2xl px-4 py-3 border calm-transition ${
              isActive
                ? "bg-[#A8C7FA]/[0.09] border-[#A8C7FA]/30"
                : "bg-white/[0.03] border-white/[0.06]"
            }`}
          >
            <!-- Speaker pill + clickable timestamp -->
            <div class="flex items-center justify-between gap-2 mb-1.5">
              <button
                type="button"
                onclick={() => openRename(seg.speakerId)}
                title="нажмите, чтобы переименовать спикера"
                class="rounded-full px-2.5 py-0.5 text-[12px] font-medium flex items-center gap-1.5 hover:brightness-110 calm-transition cursor-pointer"
                style="background: {theme.bg}; border: 1px solid {theme.border}; color: {theme.text};"
              >
                <span class="h-1.5 w-1.5 rounded-full" style="background: {theme.dot};"></span>
                <span>{speakerLabel(seg.speakerId)}</span>
              </button>

              <button
                type="button"
                onclick={() => appStore.requestSeek(seg.startMs)}
                title="перейти к моменту в видео"
                class="font-mono-tabular text-[11px] text-[#9AA0A6] hover:text-[#A8C7FA] px-2 py-0.5 rounded-full hover:bg-white/[0.06] calm-transition cursor-pointer"
              >
                {formatTimestamp(seg.startMs)}
              </button>
            </div>

            <!-- Natural-cased transcript text with clickable word-level timestamps -->
            <p class="transcript-selectable text-[15px] leading-relaxed text-[#E8EAED] max-w-[68ch]">
              {#if seg.words.length > 0}
                {#each seg.words as word, wIdx (wIdx)}
                  {@const wordActive =
                    isActive &&
                    appStore.currentTimeMs >= word.startMs &&
                    appStore.currentTimeMs <= word.endMs + 120}
                  <button
                    type="button"
                    onclick={() => appStore.requestSeek(word.startMs)}
                    class={`inline text-left rounded px-0.5 -mx-0.5 hover:bg-white/10 calm-transition cursor-pointer ${
                      wordActive ? "text-[#A8C7FA]" : ""
                    } ${matchesSearch(word.text) ? "bg-[#FDD663]/20" : ""}`}
                  >{word.text}</button>{#if wIdx < seg.words.length - 1}{" "}{/if}
                {/each}
              {:else}
                {seg.text}
              {/if}
            </p>
          </article>
        {/each}
      </div>
    {/if}
  </div>
</section>
