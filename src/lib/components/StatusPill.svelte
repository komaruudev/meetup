<script lang="ts">
  import { stageLabel } from "../format";
  import { appStore } from "../state.svelte";

  let noticeExpanded = $state(false);
  let noticeHovered = $state(false);

  let pctText = $derived(`${Math.round(appStore.pipeline.percent)}%`);
  let showFullNotice = $derived(noticeExpanded || noticeHovered);

  let headlineText = $derived.by(() => {
    const p = appStore.pipeline;
    if (p.mode === "multipass") {
      if (p.passNumber && p.totalPasses) {
        return `прогон ${p.passNumber} из ${p.totalPasses}`;
      }
      return "дополнительные прогоны";
    }
    return stageLabel(p.stage);
  });

  // Reset expand state when notice disappears
  $effect(() => {
    if (!appStore.pipeline.notice) {
      noticeExpanded = false;
      noticeHovered = false;
    }
  });
</script>

{#if appStore.pipeline.active}
  <div class="fixed bottom-4 left-1/2 -translate-x-1/2 z-40 max-w-[min(640px,92vw)]">
    <div class="glass-floating rounded-[22px] pl-4 pr-2.5 py-2.5 flex flex-col gap-2">
      <!-- Primary status row -->
      <div class="flex items-center gap-3.5">
        <span class="relative flex h-2.5 w-2.5 shrink-0 items-center justify-center">
          <span class="calm-pulse h-2.5 w-2.5 rounded-full bg-[#A8C7FA]"></span>
        </span>

        <div class="flex flex-col min-w-0 flex-1">
          <div class="flex flex-wrap items-center gap-x-2.5 gap-y-1">
            <span class="text-[13px] font-medium text-[#E8EAED] whitespace-nowrap">
              {headlineText}
            </span>

            {#if appStore.pipeline.mode === "multipass" && appStore.pipeline.passLabel}
              <span class="text-[12px] text-[#9AA0A6] truncate max-w-[240px]" title={appStore.pipeline.passLabel}>
                {appStore.pipeline.passLabel}
              </span>
            {/if}

            {#if appStore.pipeline.deviceLabel}
              <span
                class="font-mono-tabular text-[11px] text-[#9AA0A6] bg-white/[0.07] border border-white/[0.08] rounded-full px-2 py-0.5 max-w-[200px] truncate"
                title={appStore.pipeline.deviceLabel}
              >
                {appStore.pipeline.deviceLabel}
              </span>
            {/if}

            {#if appStore.pipeline.speedXrt !== null}
              <span class="font-mono-tabular text-[12px] text-[#81C995] whitespace-nowrap">
                {appStore.pipeline.speedXrt.toFixed(1)}xRT
              </span>
            {/if}

            <span class="font-mono-tabular text-[12px] text-[#A8C7FA] ml-auto pl-1">
              {pctText}
            </span>
          </div>

          <!-- Calm progress track -->
          <div class="mt-1.5 h-1 w-full min-w-[240px] rounded-full bg-white/[0.1] overflow-hidden">
            <div
              class="h-full rounded-full bg-[#A8C7FA] calm-transition"
              style="width: {Math.min(100, Math.max(2, appStore.pipeline.percent))}%"
            ></div>
          </div>
        </div>

        <button
          type="button"
          onclick={() => appStore.stopTranscription()}
          class="rounded-full bg-[#F28B82]/14 border border-[#F28B82]/30 px-3.5 py-1.5 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/24 calm-transition cursor-pointer shrink-0"
        >
          стоп
        </button>
      </div>

      <!-- Expandable full-text warning/notice row (never clipped on hover or click) -->
      {#if appStore.pipeline.notice}
        <button
          type="button"
          onclick={() => (noticeExpanded = !noticeExpanded)}
          onmouseenter={() => (noticeHovered = true)}
          onmouseleave={() => (noticeHovered = false)}
          title={appStore.pipeline.notice}
          class="w-full text-left rounded-[12px] bg-[#FDD663]/[0.09] border border-[#FDD663]/25 px-3 py-1.5 flex items-start gap-2 calm-transition hover:bg-[#FDD663]/[0.14] cursor-pointer"
        >
          <svg
            class="h-3.5 w-3.5 text-[#FDD663] shrink-0 mt-0.5"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
          >
            <circle cx="8" cy="8" r="6" />
            <path d="M8 5.2v3.3M8 10.8h.01" stroke-linecap="round" />
          </svg>
          <span
            class={`text-[11.5px] text-[#FDD663] leading-snug flex-1 ${
              showFullNotice ? "whitespace-normal break-words" : "truncate"
            }`}
          >
            {appStore.pipeline.notice}
          </span>
          <svg
            class={`h-3.5 w-3.5 text-[#FDD663]/70 shrink-0 mt-0.5 calm-transition ${
              showFullNotice ? "rotate-180" : ""
            }`}
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
          >
            <path d="M4.5 6.5L8 10l3.5-3.5" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      {/if}
    </div>
  </div>
{/if}
