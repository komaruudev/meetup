<script lang="ts">
  import {
    openFolderInExplorer,
    pickFfmpegBinary,
    pickModelsDirectory,
    unloadModels,
  } from "../api";
  import { formatBytes, formatSpeed } from "../format";
  import { appStore } from "../state.svelte";
  import type { AppSettings, DecodeMode, DevicePreference } from "../types";

  let activeTab = $state<"models" | "device" | "recognition">("models");

  $effect(() => {
    if (appStore.settingsOpen) {
      activeTab = appStore.settingsInitialTab;
    }
  });

  function updateSetting<K extends keyof AppSettings>(key: K, value: AppSettings[K]) {
    const next: AppSettings = { ...appStore.settings, [key]: value };
    void appStore.persistSettings(next);
  }

  async function handlePickModelsDir() {
    const picked = await pickModelsDirectory(appStore.settings.modelsDir);
    if (picked) {
      updateSetting("modelsDir", picked);
    }
  }

  async function handleOpenModelsDir() {
    if (appStore.settings.modelsDir) {
      try {
        await openFolderInExplorer(appStore.settings.modelsDir);
      } catch {
        appStore.showToast("не удалось открыть папку", "error");
      }
    }
  }

  async function handlePickFfmpeg() {
    const picked = await pickFfmpegBinary();
    if (picked) {
      updateSetting("ffmpegPath", picked);
    }
  }

  async function handleUnloadVram() {
    await unloadModels();
    await appStore.rescanHardware();
    appStore.showToast("память видеокарты освобождена", "info");
  }

  function isCatalogDownloaded(fileName: string): boolean {
    return appStore.models.some(
      (m) => m.fileName.toLowerCase() === fileName.toLowerCase(),
    );
  }

  function currentDeviceSelectValue(): string {
    const pref = appStore.settings.devicePreference;
    if (pref.mode === "auto") return "auto";
    if (pref.mode === "cpu") return "cpu";
    return `device:${pref.deviceId}`;
  }

  function handleDeviceChange(ev: Event) {
    const val = (ev.currentTarget as HTMLSelectElement).value;
    let pref: DevicePreference;
    if (val === "auto") {
      pref = { mode: "auto" };
    } else if (val === "cpu") {
      pref = { mode: "cpu" };
    } else {
      pref = { mode: "device", deviceId: val.replace(/^device:/, "") };
    }
    updateSetting("devicePreference", pref);
  }

  function roleBadge(role: string): string {
    switch (role) {
      case "asr":
        return "речь";
      case "vad":
        return "VAD";
      case "diarize":
        return "спикеры";
      default:
        return "GGUF";
    }
  }

  const languages = [
    { code: "auto", label: "автоопределение" },
    { code: "ru", label: "русский" },
    { code: "en", label: "english" },
    { code: "de", label: "deutsch" },
    { code: "fr", label: "français" },
    { code: "es", label: "español" },
    { code: "uk", label: "українська" },
  ];

  let gpuDevices = $derived((appStore.hardware?.devices ?? []).filter((d) => d.isGpu));
  let maxThreads = $derived(Math.max(2, appStore.hardware?.logicalCores ?? 12));
</script>

{#if appStore.settingsOpen}
  <button
    type="button"
    aria-label="закрыть настройки"
    onclick={() => (appStore.settingsOpen = false)}
    class="fixed inset-0 z-40 bg-black/50 cursor-default"
  ></button>

  <div
    role="dialog"
    aria-modal="true"
    aria-label="настройки"
    class="glass-floating fixed left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 z-50 w-[780px] max-w-[94vw] max-h-[86vh] rounded-3xl flex flex-col overflow-hidden"
  >
    <!-- Header & calm tabs -->
    <div class="flex items-center justify-between px-6 py-4 border-b border-white/[0.08] shrink-0">
      <div class="flex items-center gap-4">
        <h2 class="font-display text-[16px] font-medium text-[#E8EAED]">настройки</h2>

        <div class="flex items-center gap-1 rounded-full bg-white/[0.05] p-1 border border-white/[0.08]">
          <button
            type="button"
            onclick={() => (activeTab = "models")}
            class={`rounded-full px-3.5 py-1 text-[12px] calm-transition cursor-pointer ${
              activeTab === "models" ? "bg-[#A8C7FA]/20 text-[#A8C7FA]" : "text-[#9AA0A6]"
            }`}
          >
            модели
          </button>
          <button
            type="button"
            onclick={() => (activeTab = "device")}
            class={`rounded-full px-3.5 py-1 text-[12px] calm-transition cursor-pointer ${
              activeTab === "device" ? "bg-[#A8C7FA]/20 text-[#A8C7FA]" : "text-[#9AA0A6]"
            }`}
          >
            устройство и производительность
          </button>
          <button
            type="button"
            onclick={() => (activeTab = "recognition")}
            class={`rounded-full px-3.5 py-1 text-[12px] calm-transition cursor-pointer ${
              activeTab === "recognition" ? "bg-[#A8C7FA]/20 text-[#A8C7FA]" : "text-[#9AA0A6]"
            }`}
          >
            распознавание
          </button>
        </div>
      </div>

      <button
        type="button"
        onclick={() => (appStore.settingsOpen = false)}
        aria-label="закрыть"
        class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
      >
        ×
      </button>
    </div>

    <!-- Body -->
    <div class="flex-1 overflow-y-auto px-6 py-5 flex flex-col gap-5">
      {#if activeTab === "models"}
        <!-- Active model selectors -->
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] p-4 flex flex-col gap-2">
            <label for="asr-select" class="text-[12px] text-[#9AA0A6]">
              активная модель распознавания
            </label>
            <select
              id="asr-select"
              value={appStore.settings.activeAsrModel ?? appStore.asrModels[0]?.id ?? ""}
              onchange={(e) =>
                updateSetting(
                  "activeAsrModel",
                  (e.currentTarget as HTMLSelectElement).value || null,
                )}
              class="rounded-xl bg-[#131823] border border-white/12 px-3 py-2 text-[13px] text-[#E8EAED] outline-none focus:border-[#A8C7FA]/50"
            >
              {#if appStore.asrModels.length === 0}
                <option value="">модели не найдены</option>
              {:else}
                {#each appStore.asrModels as m (m.id)}
                  <option value={m.id}>
                    {m.fileName} · {m.quantization} · {formatBytes(m.sizeBytes)}
                  </option>
                {/each}
              {/if}
            </select>
          </div>

          <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] p-4 flex flex-col gap-3">
            <div class="flex items-center justify-between">
              <span class="text-[13px] text-[#E8EAED]">разделять спикеров</span>
              <input
                type="checkbox"
                checked={appStore.settings.diarizationEnabled}
                onchange={(e) =>
                  updateSetting(
                    "diarizationEnabled",
                    (e.currentTarget as HTMLInputElement).checked,
                  )}
                class="h-4 w-4 accent-[#A8C7FA] cursor-pointer"
              />
            </div>

            <div class="flex items-center justify-between gap-2">
              <label for="spk-hint" class="text-[12px] text-[#9AA0A6]">
                количество спикеров
              </label>
              <select
                id="spk-hint"
                value={appStore.settings.speakerCountHint === null ? "auto" : String(appStore.settings.speakerCountHint)}
                onchange={(e) => {
                  const v = (e.currentTarget as HTMLSelectElement).value;
                  updateSetting("speakerCountHint", v === "auto" ? null : Number(v));
                }}
                class="rounded-xl bg-[#131823] border border-white/12 px-2.5 py-1 text-[12px] text-[#E8EAED] outline-none"
              >
                <option value="auto">авто</option>
                {#each [2, 3, 4, 5, 6, 8, 10] as n (n)}
                  <option value={String(n)}>{n}</option>
                {/each}
              </select>
            </div>
          </div>
        </div>

        <!-- External GGUF folder & FFmpeg row -->
        <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] p-4 flex flex-col gap-3.5">
          <div class="flex flex-col gap-1.5">
            <div class="flex items-center justify-between gap-2">
              <span class="text-[12px] text-[#9AA0A6]">папка моделей GGUF</span>
              <div class="flex items-center gap-1.5">
                <button
                  type="button"
                  onclick={() => appStore.rescanModels()}
                  class="glass-chip rounded-full px-3 py-1 text-[11px] text-[#E8EAED] cursor-pointer"
                >
                  обновить список
                </button>
                <button
                  type="button"
                  onclick={handlePickModelsDir}
                  class="glass-chip rounded-full px-3 py-1 text-[11px] text-[#E8EAED] cursor-pointer"
                >
                  выбрать папку
                </button>
                <button
                  type="button"
                  onclick={handleOpenModelsDir}
                  class="glass-chip rounded-full px-3 py-1 text-[11px] text-[#E8EAED] cursor-pointer"
                >
                  открыть папку
                </button>
              </div>
            </div>
            <p class="font-mono-tabular text-[11px] text-[#9AA0A6] truncate">
              {appStore.settings.modelsDir || "не задана"}
            </p>
          </div>

          <div class="border-t border-white/[0.06] pt-3 flex items-center justify-between gap-3">
            <div class="min-w-0">
              <div class="flex items-center gap-2">
                <span
                  class="h-2 w-2 rounded-full"
                  class:bg-[#81C995]={appStore.ffmpeg.found}
                  class:bg-[#F28B82]={!appStore.ffmpeg.found}
                ></span>
                <span class="text-[13px] text-[#E8EAED]">ffmpeg</span>
                <span class="text-[12px] text-[#9AA0A6]">
                  {appStore.ffmpeg.found ? "найден" : "не обнаружен"}
                </span>
              </div>
              {#if appStore.ffmpeg.ffmpegPath}
                <p class="font-mono-tabular text-[11px] text-[#9AA0A6]/80 truncate mt-0.5">
                  {appStore.ffmpeg.ffmpegPath}
                </p>
              {/if}
            </div>
            <button
              type="button"
              onclick={handlePickFfmpeg}
              class="glass-chip rounded-full px-3.5 py-1 text-[12px] text-[#E8EAED] shrink-0 cursor-pointer"
            >
              указать ffmpeg
            </button>
          </div>
        </div>

        <!-- Scanned local GGUF headers -->
        {#if appStore.models.length > 0}
          <div class="flex flex-col gap-2">
            <span class="text-[12px] text-[#9AA0A6] px-1">
              найденные файлы GGUF ({appStore.models.length})
            </span>
            <div class="grid grid-cols-1 gap-1.5">
              {#each appStore.models as m (m.id)}
                <div class="rounded-2xl bg-white/[0.03] border border-white/[0.06] px-3.5 py-2.5 flex items-center justify-between gap-3">
                  <div class="min-w-0">
                    <p class="text-[13px] text-[#E8EAED] truncate">{m.fileName}</p>
                    <p class="font-mono-tabular text-[11px] text-[#9AA0A6] mt-0.5">
                      {m.architecture}{m.variant ? ` · ${m.variant}` : ""} · тензоров: {m.tensorCount}
                    </p>
                  </div>
                  <div class="flex items-center gap-2 shrink-0">
                    <span class="rounded-full bg-white/[0.07] px-2 py-0.5 text-[11px] text-[#9AA0A6]">
                      {roleBadge(m.role)}
                    </span>
                    <span class="font-mono-tabular text-[11px] text-[#A8C7FA] bg-[#A8C7FA]/12 rounded-full px-2 py-0.5">
                      {m.quantization}
                    </span>
                    <span class="font-mono-tabular text-[11px] text-[#9AA0A6] w-16 text-right">
                      {formatBytes(m.sizeBytes)}
                    </span>
                  </div>
                </div>
              {/each}
            </div>
          </div>
        {/if}

        <!-- Built-in verified GGUF catalog downloader -->
        <div class="flex flex-col gap-2">
          <div class="flex items-center justify-between px-1">
            <span class="text-[12px] text-[#9AA0A6]">каталог моделей для загрузки</span>
            <span class="text-[11px] text-[#9AA0A6]/75">проверка SHA-256 и докачка</span>
          </div>

          <div class="flex flex-col gap-2">
            {#each appStore.catalog as item (item.id)}
              {@const installed = isCatalogDownloaded(item.fileName)}
              {@const dl = appStore.downloads[item.id]}
              {@const pct = dl && dl.totalBytes > 0 ? Math.min(100, (dl.downloadedBytes / dl.totalBytes) * 100) : 0}
              <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] px-4 py-3 flex flex-col gap-2">
                <div class="flex items-center justify-between gap-3">
                  <div class="min-w-0">
                    <div class="flex items-center gap-2">
                      <span class="text-[14px] text-[#E8EAED] font-medium">{item.title}</span>
                      <span class="font-mono-tabular text-[11px] text-[#A8C7FA] bg-[#A8C7FA]/12 rounded-full px-2 py-0.5">
                        {item.quantization}
                      </span>
                      <span class="rounded-full bg-white/[0.07] px-2 py-0.5 text-[11px] text-[#9AA0A6]">
                        {roleBadge(item.role)}
                      </span>
                      {#if item.recommended}
                        <span class="rounded-full bg-[#81C995]/15 text-[#81C995] px-2 py-0.5 text-[11px]">
                          рекомендуется
                        </span>
                      {/if}
                    </div>
                    <p class="text-[12px] text-[#9AA0A6] mt-0.5">{item.subtitle}</p>
                  </div>

                  <div class="flex items-center gap-2.5 shrink-0">
                    <span class="font-mono-tabular text-[12px] text-[#9AA0A6]">
                      {formatBytes(item.sizeBytes)}
                    </span>

                    {#if installed}
                      <span class="rounded-full bg-[#81C995]/15 border border-[#81C995]/30 px-3 py-1 text-[12px] text-[#81C995]">
                        установлена
                      </span>
                    {:else if dl}
                      <button
                        type="button"
                        onclick={() => appStore.stopModelDownload(item.id)}
                        class="rounded-full bg-[#F28B82]/15 border border-[#F28B82]/30 px-3 py-1 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/25 calm-transition cursor-pointer"
                      >
                        отмена
                      </button>
                    {:else}
                      <button
                        type="button"
                        onclick={() => appStore.startModelDownload(item.id)}
                        class="rounded-full bg-[#A8C7FA]/18 border border-[#A8C7FA]/35 px-3.5 py-1 text-[12px] text-[#A8C7FA] hover:bg-[#A8C7FA]/28 calm-transition cursor-pointer"
                      >
                        скачать
                      </button>
                    {/if}
                  </div>
                </div>

                {#if dl}
                  <div class="flex flex-col gap-1 pt-1">
                    <div class="flex items-center justify-between font-mono-tabular text-[11px] text-[#9AA0A6]">
                      <span>
                        {dl.phase === "verifying"
                          ? "проверка контрольной суммы SHA-256"
                          : `${formatBytes(dl.downloadedBytes)} / ${formatBytes(dl.totalBytes)} · ${formatSpeed(dl.speedBytesPerSec)}`}
                      </span>
                      <span class="text-[#A8C7FA]">{Math.round(pct)}%</span>
                    </div>
                    <div class="h-1 w-full rounded-full bg-white/10 overflow-hidden">
                      <div
                        class="h-full rounded-full bg-[#A8C7FA] calm-transition"
                        style="width: {dl.phase === 'verifying' ? 100 : pct}%"
                      ></div>
                    </div>
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      {:else if activeTab === "device"}
        <!-- Hardware discovery & compute selector -->
        <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] p-4 flex flex-col gap-3">
          <div class="flex items-center justify-between">
            <label for="device-select" class="text-[13px] text-[#E8EAED]">
              вычислительное устройство
            </label>
            <button
              type="button"
              onclick={() => appStore.rescanHardware()}
              class="glass-chip rounded-full px-3 py-1 text-[11px] text-[#E8EAED] cursor-pointer"
            >
              обновить устройства
            </button>
          </div>

          <select
            id="device-select"
            value={currentDeviceSelectValue()}
            onchange={handleDeviceChange}
            class="rounded-xl bg-[#131823] border border-white/12 px-3 py-2.5 text-[13px] text-[#E8EAED] outline-none focus:border-[#A8C7FA]/50"
          >
            <option value="auto">авто — видеокарта при наличии памяти</option>
            {#each gpuDevices as dev (dev.id)}
              <option value={`device:${dev.id}`}>
                {dev.description || dev.name} ({dev.backendKind.toUpperCase()})
                {#if dev.vramTotalBytes > 0}
                  · VRAM {formatBytes(dev.vramFreeBytes || dev.vramTotalBytes)} / {formatBytes(dev.vramTotalBytes)}
                {/if}
              </option>
            {/each}
            <option value="cpu">только процессор</option>
          </select>

          <p class="text-[12px] text-[#9AA0A6]">
            в режиме авто проверяется запас видеопамяти (размер модели × 1.35) — при нехватке VRAM инференс безопасно переключится на CPU
          </p>
        </div>

        <!-- Detected hardware cards -->
        {#if appStore.hardware}
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <div class="rounded-2xl bg-white/[0.03] border border-white/[0.06] p-4 flex flex-col gap-1">
              <span class="text-[12px] text-[#9AA0A6]">процессор (CPU)</span>
              <span class="text-[14px] text-[#E8EAED] font-mono-tabular">
                {appStore.hardware.logicalCores} потоков · {appStore.hardware.hasAvx2 ? "AVX2 активен" : "базовый SIMD"}
              </span>
            </div>

            <div class="rounded-2xl bg-white/[0.03] border border-white/[0.06] p-4 flex flex-col gap-1">
              <span class="text-[12px] text-[#9AA0A6]">графические бэкенды</span>
              <div class="flex flex-wrap gap-1.5 mt-0.5">
                <span
                  class={`font-mono-tabular text-[11px] rounded-full px-2.5 py-0.5 border ${
                    appStore.hardware.vulkanAvailable
                      ? "bg-[#81C995]/15 border-[#81C995]/30 text-[#81C995]"
                      : "bg-white/[0.05] border-white/10 text-[#9AA0A6]"
                  }`}
                >
                  Vulkan
                </span>
                {#if appStore.hardware.cudaAvailable}
                  <span class="font-mono-tabular text-[11px] rounded-full px-2.5 py-0.5 bg-[#81C995]/15 border border-[#81C995]/30 text-[#81C995]">
                    CUDA
                  </span>
                {/if}
                {#if appStore.hardware.metalAvailable}
                  <span class="font-mono-tabular text-[11px] rounded-full px-2.5 py-0.5 bg-[#81C995]/15 border border-[#81C995]/30 text-[#81C995]">
                    Metal
                  </span>
                {/if}
              </div>
            </div>
          </div>

          {#if gpuDevices.length > 0}
            <div class="flex flex-col gap-1.5">
              <span class="text-[12px] text-[#9AA0A6] px-1">обнаруженные видеокарты</span>
              {#each gpuDevices as dev (dev.id)}
                <div class="rounded-2xl bg-white/[0.03] border border-white/[0.06] px-4 py-3 flex items-center justify-between gap-3">
                  <div class="min-w-0">
                    <p class="text-[13px] text-[#E8EAED] truncate">{dev.description || dev.name}</p>
                    <p class="font-mono-tabular text-[11px] text-[#9AA0A6] mt-0.5">
                      {dev.backendKind.toUpperCase()} · {dev.isDiscrete ? "дискретная" : "встроенная"}
                    </p>
                  </div>
                  {#if dev.vramTotalBytes > 0}
                    <div class="text-right font-mono-tabular text-[12px] text-[#E8EAED] shrink-0">
                      <div>{formatBytes(dev.vramFreeBytes)} свободно</div>
                      <div class="text-[11px] text-[#9AA0A6]">из {formatBytes(dev.vramTotalBytes)} VRAM</div>
                    </div>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        {/if}

        <!-- CPU thread slider & VRAM idle unload -->
        <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] p-4 flex flex-col gap-4">
          <div class="flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <label for="cpu-threads" class="text-[13px] text-[#E8EAED]">
                потоки процессора
              </label>
              <span class="font-mono-tabular text-[13px] text-[#A8C7FA]">
                {appStore.settings.cpuThreads}
              </span>
            </div>
            <input
              id="cpu-threads"
              type="range"
              min="1"
              max={maxThreads}
              step="1"
              value={appStore.settings.cpuThreads}
              oninput={(e) =>
                updateSetting("cpuThreads", Number((e.currentTarget as HTMLInputElement).value))}
              class="calm-slider w-full"
            />
          </div>

          <div class="border-t border-white/[0.06] pt-3 flex items-center justify-between gap-4">
            <div>
              <p class="text-[13px] text-[#E8EAED]">выгружать модель из VRAM после завершения</p>
              <p class="text-[12px] text-[#9AA0A6] mt-0.5">
                освобождает видеопамять в простое — полезно для видеокарт на 2–4 ГБ
              </p>
            </div>
            <input
              type="checkbox"
              checked={appStore.settings.unloadVramAfterRun}
              onchange={(e) =>
                updateSetting(
                  "unloadVramAfterRun",
                  (e.currentTarget as HTMLInputElement).checked,
                )}
              class="h-4 w-4 accent-[#A8C7FA] cursor-pointer shrink-0"
            />
          </div>

          <div class="flex justify-end">
            <button
              type="button"
              onclick={handleUnloadVram}
              class="glass-chip rounded-full px-3.5 py-1.5 text-[12px] text-[#9AA0A6] hover:text-[#E8EAED] cursor-pointer"
            >
              освободить VRAM сейчас
            </button>
          </div>
        </div>
      {:else}
        <!-- Recognition settings -->
        <div class="rounded-2xl bg-white/[0.04] border border-white/[0.07] p-4 flex flex-col gap-4">
          <div class="flex items-center justify-between gap-4">
            <div>
              <label for="lang-select" class="text-[13px] text-[#E8EAED]">язык речи</label>
              <p class="text-[12px] text-[#9AA0A6] mt-0.5">
                автоопределение подходит для двуязычных митапов с английскими терминами
              </p>
            </div>
            <select
              id="lang-select"
              value={appStore.settings.language}
              onchange={(e) =>
                updateSetting("language", (e.currentTarget as HTMLSelectElement).value)}
              class="rounded-xl bg-[#131823] border border-white/12 px-3 py-2 text-[13px] text-[#E8EAED] outline-none"
            >
              {#each languages as lang (lang.code)}
                <option value={lang.code}>{lang.label}</option>
              {/each}
            </select>
          </div>

          <div class="border-t border-white/[0.06] pt-4 flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <label for="vad-slider" class="text-[13px] text-[#E8EAED]">
                порог детектора речи (VAD)
              </label>
              <span class="font-mono-tabular text-[13px] text-[#A8C7FA]">
                {appStore.settings.vadThreshold.toFixed(2)}
              </span>
            </div>
            <input
              id="vad-slider"
              type="range"
              min="0.15"
              max="0.85"
              step="0.01"
              value={appStore.settings.vadThreshold}
              oninput={(e) =>
                updateSetting("vadThreshold", Number((e.currentTarget as HTMLInputElement).value))}
              class="calm-slider w-full"
            />
            <p class="text-[12px] text-[#9AA0A6]">
              ниже — чувствительнее к тихим голосам · выше — строже отсекает фоновый шум
            </p>
          </div>

          <div class="border-t border-white/[0.06] pt-4 flex flex-col gap-2.5">
            <span class="text-[13px] text-[#E8EAED]">режим декодирования</span>
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              {#each [
                { id: "greedy" as DecodeMode, title: "быстрый greedy", desc: "минимальная задержка и максимальный xRT" },
                { id: "beamSearch" as DecodeMode, title: "точный beam search", desc: "аккуратнее на сложных фразах и акцентах" },
              ] as mode (mode.id)}
                <button
                  type="button"
                  onclick={() => updateSetting("decodeMode", mode.id)}
                  class={`rounded-2xl border p-3.5 text-left calm-transition cursor-pointer ${
                    appStore.settings.decodeMode === mode.id
                      ? "bg-[#A8C7FA]/12 border-[#A8C7FA]/40"
                      : "bg-white/[0.03] border-white/[0.07]"
                  }`}
                >
                  <p class="text-[13px] font-medium text-[#E8EAED]">{mode.title}</p>
                  <p class="text-[12px] text-[#9AA0A6] mt-0.5">{mode.desc}</p>
                </button>
              {/each}
            </div>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}
