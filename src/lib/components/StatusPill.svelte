<script lang="ts">
  import { stageLabel } from "../format";
  import { appStore } from "../state.svelte";

  let pctText = $derived(`${Math.round(appStore.pipeline.percent)}%`);
</script>

{#if appStore.pipeline.active}
  <div class="fixed bottom-5 left-1/2 -translate-x-1/2 z-40 max-w-[92vw]">
    <div class="glass-floating rounded-full pl-4 pr-2.5 py-2 flex items-center gap-3.5">
      <!-- Subtle breathing activity dot -->
      <span class="relative flex h-2.5 w-2.5 shrink-0">
        <span class="h-2.5 w-2.5 rounded-full bg-[#A8C7FA]"></span>
      </span>

      <div class="flex flex-col min-w-0">
        <div class="flex items-center gap-2.5">
          <span class="text-[13px] font-medium text-[#E8EAED] whitespace-nowrap">
            {stageLabel(appStore.pipeline.stage)}
          </span>

          {#if appStore.pipeline.deviceLabel}
            <span
              class="font-mono-tabular text-[11px] text-[#9AA0A6] bg-white/[0.07] rounded-full px-2 py-0.5 max-w-[190px] truncate"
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

          <span class="font-mono-tabular text-[12px] text-[#A8C7FA] w-9 text-right">
            {pctText}
          </span>
        </div>

        <!-- Thin calm progress track -->
        <div class="mt-1.5 h-1 w-full min-w-[240px] rounded-full bg-white/10 overflow-hidden">
          <div
            class="h-full rounded-full bg-[#A8C7FA] calm-transition"
            style="width: {Math.min(100, Math.max(2, appStore.pipeline.percent))}%"
          ></div>
        </div>

        {#if appStore.pipeline.notice}
          <span class="mt-1 text-[11px] text-[#FDD663] truncate max-w-[340px]">
            {appStore.pipeline.notice}
          </span>
        {/if}
      </div>

      <button
        type="button"
        onclick={() => appStore.stopTranscription()}
        class="rounded-full bg-[#F28B82]/15 border border-[#F28B82]/30 px-3.5 py-1 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/25 calm-transition cursor-pointer shrink-0"
      >
        стоп
      </button>
    </div>
  </div>
{/if}
