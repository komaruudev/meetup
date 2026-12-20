<script lang="ts">
  import { onMount } from "svelte";
  import { getCudaStatus, setCudaEnabled, type CudaStatus } from "../api";

  let state = $state<CudaStatus | null>(null);
  let busy = $state(false);
  let failure = $state("");

  onMount(() => {
    let mounted = true;
    void getCudaStatus().then(
      (value) => { if (mounted) state = value; },
      () => { if (mounted) failure = "не удалось прочитать состояние CUDA"; },
    );
    return () => { mounted = false; };
  });

  async function toggle() {
    if (!state?.supported || busy) return;
    busy = true;
    failure = "";
    try {
      // Only a confirmed native response may move the switch to "on".
      state = await setCudaEnabled(!state.requested);
    } catch {
      failure = "не удалось подтвердить состояние CUDA";
      try { state = await getCudaStatus(); }
      catch { state = null; }
    } finally { busy = false; }
  }
</script>

{#if state?.supported || failure}
  <section class="rounded-[18px] border border-white/[0.08] bg-white/[0.025] p-4">
    <div class="flex items-center justify-between gap-4">
      <div>
        <h3 class="text-[14px] font-medium text-[#E8EAED]">ускорение NVIDIA CUDA</h3>
        <p class="mt-1 text-[12px] text-[#9AA0A6]">
          библиотеки проверяются отдельно · настройка применяется при следующем запуске
        </p>
      </div>
      <button type="button" role="switch" aria-label="ускорение NVIDIA CUDA"
        aria-checked={state?.requested ?? false} disabled={busy || !state}
        onclick={toggle}
        class="rounded-full border border-white/15 px-3 py-1.5 text-[13px] text-[#E8EAED] disabled:opacity-60">
        {busy ? "проверка" : state?.requested ? "включено" : "выключено"}
      </button>
    </div>
    <p aria-live="polite" class="mt-2 text-[12px] text-[#A8C7FA]">
      {#if failure}{failure}
      {:else if state?.notice}{state.notice}
      {:else if state && state.requested !== state.active}перезапусти приложение, чтобы применить настройку
      {:else if state?.active}библиотеки загружены · устройство CUDA доступно
      {/if}
    </p>
  </section>
{/if}
