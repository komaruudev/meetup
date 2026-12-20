<script lang="ts">
  import { onMount } from "svelte";
  import { getCudaStatus, setCudaEnabled, type CudaStatus } from "../api";

  let cudaStatus = $state<CudaStatus | null>(null);
  let busy = $state(false);
  let failure = $state("");

  onMount(() => {
    let mounted = true;
    void getCudaStatus().then(
      (value) => { if (mounted) cudaStatus = value; },
      () => { if (mounted) failure = "не удалось прочитать состояние CUDA"; },
    );
    return () => { mounted = false; };
  });

  async function toggle() {
    if (!cudaStatus?.configurable || busy) return;
    busy = true;
    failure = "";
    try {
      // Only a confirmed native response may move the switch to "on".
      cudaStatus = await setCudaEnabled(!cudaStatus.requested);
    } catch {
      failure = "не удалось подтвердить состояние CUDA";
      try { cudaStatus = await getCudaStatus(); }
      catch { cudaStatus = null; }
    } finally { busy = false; }
  }
</script>

{#if cudaStatus?.configurable || cudaStatus?.notice || failure}
  <section class="rounded-[18px] border border-white/[0.08] bg-white/[0.025] p-4">
    <div class="flex items-center justify-between gap-4">
      <div>
        <h3 class="text-[14px] font-medium text-[#E8EAED]">ускорение NVIDIA CUDA</h3>
        <p class="mt-1 text-[12px] text-[#9AA0A6]">
          библиотеки проверяются отдельно · настройка применяется при следующем запуске
        </p>
      </div>
      <button type="button" role="switch" aria-label="ускорение NVIDIA CUDA"
        aria-checked={cudaStatus?.requested ?? false} disabled={busy || !cudaStatus?.configurable}
        onclick={toggle}
        class="rounded-full border border-white/15 px-3 py-1.5 text-[13px] text-[#E8EAED] disabled:opacity-60">
        {busy ? "проверка" : cudaStatus?.requested ? "включено" : "выключено"}
      </button>
    </div>
    <p aria-live="polite" class="mt-2 text-[12px] text-[#A8C7FA]">
      {#if failure}{failure}
      {:else if cudaStatus?.notice}{cudaStatus.notice}{/if}
      {#if cudaStatus && cudaStatus.requested !== cudaStatus.active}перезапусти приложение, чтобы применить настройку
      {:else if cudaStatus?.active}библиотеки загружены · устройство CUDA доступно
      {/if}
    </p>
  </section>
{/if}
