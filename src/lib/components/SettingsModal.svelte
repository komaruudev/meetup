<script lang="ts">
  import {
    openFolderInExplorer,
    pickFfmpegBinary,
    pickModelsDirectory,
    unloadModels,
  } from "../api";
  import { formatBytes, formatSpeed } from "../format";
  import { appStore } from "../state.svelte";
  import CudaSettings from "./CudaSettings.svelte";
  import type { AiSettings, AppSettings, DecodeMode, DevicePreference, SettingsTab } from "../types";

  let activeTab = $state<SettingsTab>("models");

  // Local reactive draft for AI Provider tab so typing feels instant & zero-jitter
  let aiBaseUrl = $state("");
  let aiApiKey = $state("");
  let aiModelName = $state("");
  let aiTemperature = $state(0.25);
  let aiPromptPreset = $state("meetup_standard");
  let showApiKey = $state(false);
  let modelDropdownOpen = $state(false);

  const AI_URL_PRESETS = [
    { label: "локальный 127.0.0.1:1234/v1", url: "http://127.0.0.1:1234/v1" },
    { label: "ollama 127.0.0.1:11434/v1", url: "http://127.0.0.1:11434/v1" },
    { label: "openai / совместимый", url: "https://api.openai.com/v1" },
  ] as const;

  const SYSTEM_PROMPT_PRESETS = [
    {
      id: "meetup_standard",
      label: "стандартный",
      hint: "сбалансированный структурированный конспект митапа для команды",
    },
    {
      id: "executive_brief",
      label: "краткий",
      hint: "сжатый управленческий итог — выводы, риски, решения и ответственные",
    },
    {
      id: "technical_deep_dive",
      label: "технический",
      hint: "подробный инженерный разбор — архитектура, сервисы, метрики, компромиссы",
    },
    {
      id: "action_focused",
      label: "акцент на задачах",
      hint: "максимум внимания договорённостям, поручениям и открытым вопросам",
    },
  ] as const;

  const BUILTIN_PRESET_IDS = new Set<string>(SYSTEM_PROMPT_PRESETS.map((p) => p.id));

  let isCustomSystemPrompt = $derived(
    aiPromptPreset.trim().length > 0 && !BUILTIN_PRESET_IDS.has(aiPromptPreset.trim()),
  );

  let activePresetHint = $derived.by(() => {
    const found = SYSTEM_PROMPT_PRESETS.find((p) => p.id === aiPromptPreset.trim());
    return found?.hint ?? SYSTEM_PROMPT_PRESETS[0].hint;
  });

  let filteredAiModels = $derived.by(() => {
    const q = aiModelName.trim().toLowerCase();
    if (!q) return appStore.aiModels;
    const exactMatch = appStore.aiModels.some((m) => m.id.toLowerCase() === q);
    if (exactMatch) return appStore.aiModels;
    return appStore.aiModels.filter((m) => m.id.toLowerCase().includes(q));
  });

  $effect(() => {
    if (appStore.settingsOpen) {
      activeTab = appStore.settingsInitialTab;
      aiBaseUrl = appStore.aiSettings.baseUrl;
      aiApiKey = appStore.aiSettings.apiKey;
      aiModelName = appStore.aiSettings.modelName;
      aiTemperature = appStore.aiSettings.temperature;
      aiPromptPreset = appStore.aiSettings.systemPromptPreset || "meetup_standard";
      modelDropdownOpen = false;
    }
  });

  function updateSetting<K extends keyof AppSettings>(key: K, value: AppSettings[K]) {
    void appStore.persistSettings({ [key]: value });
  }

  function buildAiSettingsSnapshot(): AiSettings {
    return {
      baseUrl: aiBaseUrl.trim(),
      apiKey: aiApiKey,
      modelName: aiModelName.trim(),
      systemPromptPreset: aiPromptPreset.trim() || "meetup_standard",
      temperature: aiTemperature,
    };
  }

  async function saveAiDraft() {
    await appStore.persistAiSettings(buildAiSettingsSnapshot());
  }

  async function applyUrlPreset(url: string) {
    aiBaseUrl = url;
    appStore.aiConnectionStatus = null;
    await saveAiDraft();
  }

  async function selectAiModel(modelId: string) {
    aiModelName = modelId;
    modelDropdownOpen = false;
    await saveAiDraft();
  }

  async function handleFetchModels() {
    await saveAiDraft();
    const list = await appStore.refreshAiModels(aiBaseUrl, aiApiKey);
    if (list.length > 0) {
      if (!aiModelName.trim()) {
        aiModelName = list[0].id;
      }
      modelDropdownOpen = true;
    }
  }

  async function handleTestConnection() {
    await saveAiDraft();
    const res = await appStore.checkAiConnection(aiBaseUrl, aiApiKey, aiModelName);
    if (res && !aiModelName.trim() && res.models.length > 0) {
      aiModelName = res.models[0].id;
    }
  }

  function selectSystemPreset(presetId: string) {
    aiPromptPreset = presetId;
    void saveAiDraft();
  }

  function handleCustomInstructionsInput(ev: Event) {
    const text = (ev.currentTarget as HTMLTextAreaElement).value;
    aiPromptPreset = text.trim() ? text : "meetup_standard";
  }

  async function handlePickModelsDir() {
    const picked = await pickModelsDirectory(appStore.settingsPreview.modelsDir);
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
    const pref = appStore.settingsPreview.devicePreference;
    if (pref.mode === "auto") return "auto";
    if (pref.mode === "cpu") return "cpu";
    const devices = appStore.hardware?.devices ?? [];
    const exact = devices.find((device) => device.id === pref.deviceId);
    // Migrate display of older bare PCI/UUID preferences without rewriting saved settings.
    const legacy = (kind?: string) => devices.find((device) =>
      (!kind || device.backendKind === kind) && device.id.slice(device.id.indexOf(":") + 1) === pref.deviceId,
    );
    return `device:${(exact ?? legacy("vulkan") ?? legacy())?.id ?? pref.deviceId}`;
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

  function closeModal() {
    if (activeTab === "ai") {
      void saveAiDraft();
    }
    appStore.settingsOpen = false;
  }

  const tabs: { id: SettingsTab; label: string }[] = [
    { id: "models", label: "модели" },
    { id: "device", label: "устройство" },
    { id: "recognition", label: "распознавание" },
    { id: "ai", label: "ии и саммари" },
  ];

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

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && appStore.settingsOpen) {
      closeModal();
    }
  }}
/>

{#if appStore.settingsOpen}
  <button
    type="button"
    aria-label="закрыть настройки"
    onclick={closeModal}
    class="fixed inset-0 z-40 bg-black/55 cursor-default"
  ></button>

  <div
    role="dialog"
    aria-modal="true"
    aria-label="настройки"
    class="glass-floating fixed left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 z-50 w-[800px] max-w-[94vw] max-h-[86vh] rounded-[24px] flex flex-col overflow-hidden"
  >
    <!-- Header & calm lowercase segmented tabs -->
    <div class="flex flex-wrap items-center justify-between gap-3 px-6 py-4 border-b border-white/[0.08] shrink-0">
      <div class="flex flex-wrap items-center gap-4">
        <h2 class="font-display text-[16px] font-medium text-[#E8EAED]">настройки</h2>

        <div role="tablist" aria-label="разделы настроек" class="glass-segment rounded-full p-1 flex items-center gap-0.5">
          {#each tabs as tab (tab.id)}
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === tab.id}
              onclick={() => {
                if (activeTab === "ai" && tab.id !== "ai") void saveAiDraft();
                activeTab = tab.id;
              }}
              class={`rounded-full px-3.5 py-1 text-[12px] calm-transition cursor-pointer ${
                activeTab === tab.id
                  ? "bg-[#A8C7FA]/18 text-[#A8C7FA] font-medium shadow-[inset_0_1px_0_rgba(255,255,255,0.14)]"
                  : "text-[#9AA0A6] hover:text-[#E8EAED]"
              }`}
            >
              {tab.label}
            </button>
          {/each}
        </div>
      </div>

      <button
        type="button"
        onclick={closeModal}
        aria-label="закрыть"
        class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] calm-transition cursor-pointer"
      >
        <svg class="h-4 w-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" stroke-linecap="round" />
        </svg>
      </button>
    </div>

    <!-- Body -->
    <div class="flex-1 overflow-y-auto px-6 py-5 flex flex-col gap-5">
      {#if activeTab === "models"}
        <!-- Active model & diarization section -->
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 grid grid-cols-1 sm:grid-cols-2 gap-5">
          <div class="flex flex-col gap-2">
            <label for="asr-select" class="text-[12px] text-[#9AA0A6]">
              активная модель распознавания
            </label>
            <select
              id="asr-select"
              value={appStore.settingsPreview.activeAsrModel ?? appStore.asrModels[0]?.id ?? ""}
              onchange={(e) =>
                updateSetting(
                  "activeAsrModel",
                  (e.currentTarget as HTMLSelectElement).value || null,
                )}
              class="glass-input rounded-[12px] px-3 py-2 text-[13px]"
            >
              {#if appStore.asrModels.length === 0}
                <option value="" class="bg-[#131823]">модели не найдены</option>
              {:else}
                {#each appStore.asrModels as m (m.id)}
                  <option value={m.id} class="bg-[#131823]">
                    {m.fileName} · {m.quantization} · {formatBytes(m.sizeBytes)}
                  </option>
                {/each}
              {/if}
            </select>
          </div>

          <div class="flex flex-col justify-between gap-3 sm:border-l sm:border-white/[0.07] sm:pl-5">
            <div class="flex items-center justify-between gap-3">
              <span class="text-[13px] text-[#E8EAED]">разделять спикеров</span>
              <button
                type="button"
                role="switch"
                aria-checked={appStore.settingsPreview.diarizationEnabled}
                aria-label="разделять спикеров"
                onclick={() =>
                  updateSetting("diarizationEnabled", !appStore.settingsPreview.diarizationEnabled)}
                class="pixel-switch"
              >
                <span class="pixel-switch-thumb"></span>
              </button>
            </div>

            <div class="flex items-center justify-between gap-2">
              <label for="spk-hint" class="text-[12px] text-[#9AA0A6]">
                количество спикеров
              </label>
              <select
                id="spk-hint"
                value={appStore.settingsPreview.speakerCountHint === null
                  ? "auto"
                  : String(appStore.settingsPreview.speakerCountHint)}
                onchange={(e) => {
                  const v = (e.currentTarget as HTMLSelectElement).value;
                  updateSetting("speakerCountHint", v === "auto" ? null : Number(v));
                }}
                class="glass-input rounded-[12px] px-2.5 py-1 text-[12px]"
              >
                <option value="auto" class="bg-[#131823]">авто</option>
                {#each [2, 3, 4, 5, 6, 8, 10] as n (n)}
                  <option value={String(n)} class="bg-[#131823]">{n}</option>
                {/each}
              </select>
            </div>
          </div>
        </div>

        <!-- External GGUF folder & FFmpeg -->
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 flex flex-col gap-3.5">
          <div class="flex flex-col gap-1.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <span class="text-[12px] text-[#9AA0A6]">папка моделей GGUF</span>
              <div class="flex items-center gap-1.5">
                <button
                  type="button"
                  onclick={() => appStore.rescanModels()}
                  class="glass-chip rounded-full px-3 py-1 text-[11.5px] text-[#E8EAED] cursor-pointer"
                >
                  обновить список
                </button>
                <button
                  type="button"
                  onclick={handlePickModelsDir}
                  class="glass-chip rounded-full px-3 py-1 text-[11.5px] text-[#E8EAED] cursor-pointer"
                >
                  выбрать папку
                </button>
                <button
                  type="button"
                  onclick={handleOpenModelsDir}
                  class="glass-chip rounded-full px-3 py-1 text-[11.5px] text-[#E8EAED] cursor-pointer"
                >
                  открыть папку
                </button>
              </div>
            </div>
            <p class="font-mono-tabular text-[11.5px] text-[#9AA0A6] truncate">
              {appStore.settingsPreview.modelsDir || "не задана"}
            </p>
          </div>

          <div class="border-t border-white/[0.07] pt-3.5 flex items-center justify-between gap-3">
            <div class="min-w-0">
              <div class="flex items-center gap-2">
                <span
                  class="h-2 w-2 rounded-full"
                  class:bg-[#81C995]={appStore.ffmpeg.found}
                  class:bg-[#F28B82]={!appStore.ffmpeg.found}
                ></span>
                <span class="text-[13px] text-[#E8EAED]">FFmpeg</span>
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

        <!-- Scanned local GGUF headers (flat hairline list) -->
        {#if appStore.models.length > 0}
          <div class="flex flex-col gap-2">
            <span class="text-[12px] text-[#9AA0A6] px-1">
              найденные файлы GGUF ({appStore.models.length})
            </span>
            <div class="rounded-[18px] bg-white/[0.025] border border-white/[0.08] divide-y divide-white/[0.06]">
              {#each appStore.models as m (m.id)}
                <div class="px-4 py-2.5 flex items-center justify-between gap-3">
                  <div class="min-w-0">
                    <p class="text-[13px] text-[#E8EAED] truncate">{m.fileName}</p>
                    <p class="font-mono-tabular text-[11px] text-[#9AA0A6] mt-0.5">
                      {m.architecture}{m.variant ? ` · ${m.variant}` : ""} · тензоров: {m.tensorCount}
                    </p>
                  </div>
                  <div class="flex items-center gap-2 shrink-0">
                    <span class="rounded-full bg-white/[0.06] px-2 py-0.5 text-[11px] text-[#9AA0A6]">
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

          <div class="rounded-[18px] bg-white/[0.025] border border-white/[0.08] divide-y divide-white/[0.06]">
            {#each appStore.catalog as item (item.id)}
              {@const installed = isCatalogDownloaded(item.fileName)}
              {@const dl = appStore.downloads[item.id]}
              {@const pct = dl && dl.totalBytes > 0 ? Math.min(100, (dl.downloadedBytes / dl.totalBytes) * 100) : 0}
              <div class="px-4 py-3.5 flex flex-col gap-2">
                <div class="flex items-center justify-between gap-3">
                  <div class="min-w-0">
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="text-[14px] text-[#E8EAED] font-medium">{item.title}</span>
                      <span class="font-mono-tabular text-[11px] text-[#A8C7FA] bg-[#A8C7FA]/12 rounded-full px-2 py-0.5">
                        {item.quantization}
                      </span>
                      <span class="rounded-full bg-white/[0.06] px-2 py-0.5 text-[11px] text-[#9AA0A6]">
                        {roleBadge(item.role)}
                      </span>
                      {#if item.recommended}
                        <span class="rounded-full bg-[#81C995]/14 text-[#81C995] px-2 py-0.5 text-[11px]">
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
                      <span class="rounded-full bg-[#81C995]/14 border border-[#81C995]/28 px-3 py-1 text-[12px] text-[#81C995]">
                        установлена
                      </span>
                    {:else if dl}
                      <button
                        type="button"
                        onclick={() => appStore.stopModelDownload(item.id)}
                        class="rounded-full bg-[#F28B82]/14 border border-[#F28B82]/30 px-3 py-1 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/24 calm-transition cursor-pointer"
                      >
                        отмена
                      </button>
                    {:else}
                      <button
                        type="button"
                        onclick={() => appStore.startModelDownload(item.id)}
                        class="glass-btn-tonal rounded-full px-3.5 py-1 text-[12px] cursor-pointer"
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
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 flex flex-col gap-3">
          <div class="flex items-center justify-between">
            <label for="device-select" class="text-[13px] text-[#E8EAED]">
              вычислительное устройство
            </label>
            <button
              type="button"
              onclick={() => appStore.rescanHardware()}
              class="glass-chip rounded-full px-3 py-1 text-[11.5px] text-[#E8EAED] cursor-pointer"
            >
              обновить устройства
            </button>
          </div>

          <select
            id="device-select"
            value={currentDeviceSelectValue()}
            onchange={handleDeviceChange}
            class="glass-input rounded-[12px] px-3 py-2.5 text-[13px]"
          >
            <option value="auto" class="bg-[#131823]">авто — видеокарта при наличии памяти</option>
            {#each gpuDevices as dev (dev.id)}
              <option value={`device:${dev.id}`} class="bg-[#131823]">
                {dev.description || dev.name} ({dev.backendKind.toUpperCase()})
                {#if dev.vramTotalBytes > 0}
                  · VRAM {formatBytes(dev.vramFreeBytes || dev.vramTotalBytes)} / {formatBytes(dev.vramTotalBytes)}
                {/if}
              </option>
            {/each}
            <option value="cpu" class="bg-[#131823]">только процессор</option>
          </select>

          <p class="text-[12px] text-[#9AA0A6] leading-relaxed">
            в режиме авто проверяется запас видеопамяти (размер модели × 1.35) — при нехватке VRAM инференс безопасно переключится на CPU
          </p>
        </div>

        <CudaSettings />

        {#if appStore.hardware}
          <div class="rounded-[18px] bg-white/[0.025] border border-white/[0.08] divide-y divide-white/[0.07]">
            <div class="p-4 grid grid-cols-1 sm:grid-cols-2 gap-4">
              <div class="flex flex-col gap-1">
                <span class="text-[12px] text-[#9AA0A6]">процессор (CPU)</span>
                <span class="text-[14px] text-[#E8EAED] font-mono-tabular">
                  {appStore.hardware.logicalCores} потоков · {appStore.hardware.hasAvx2 ? "AVX2 активен" : "базовый SIMD"}
                </span>
              </div>

              <div class="flex flex-col gap-1.5 sm:border-l sm:border-white/[0.07] sm:pl-4">
                <span class="text-[12px] text-[#9AA0A6]">графические бэкенды</span>
                <div class="flex flex-wrap gap-1.5">
                  <span
                    class={`font-mono-tabular text-[11px] rounded-full px-2.5 py-0.5 border ${
                      appStore.hardware.vulkanAvailable
                        ? "bg-[#81C995]/14 border-[#81C995]/28 text-[#81C995]"
                        : "bg-white/[0.05] border-white/10 text-[#9AA0A6]"
                    }`}
                  >
                    Vulkan
                  </span>
                  {#if appStore.hardware.cudaAvailable}
                    <span class="font-mono-tabular text-[11px] rounded-full px-2.5 py-0.5 bg-[#81C995]/14 border border-[#81C995]/28 text-[#81C995]">
                      CUDA
                    </span>
                  {/if}
                  {#if appStore.hardware.metalAvailable}
                    <span class="font-mono-tabular text-[11px] rounded-full px-2.5 py-0.5 bg-[#81C995]/14 border border-[#81C995]/28 text-[#81C995]">
                      Metal
                    </span>
                  {/if}
                </div>
              </div>
            </div>

            {#each gpuDevices as dev (dev.id)}
              <div class="px-4 py-3 flex items-center justify-between gap-3">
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

        <!-- CPU thread slider & VRAM idle unload -->
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 flex flex-col gap-4">
          <div class="flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <label for="cpu-threads" class="text-[13px] text-[#E8EAED]">
                потоки процессора
              </label>
              <span class="font-mono-tabular text-[13px] text-[#A8C7FA]">
                {appStore.settingsPreview.cpuThreads}
              </span>
            </div>
            <input
              id="cpu-threads"
              type="range"
              min="1"
              max={maxThreads}
              step="1"
              value={appStore.settingsPreview.cpuThreads}
              oninput={(e) =>
                updateSetting("cpuThreads", Number((e.currentTarget as HTMLInputElement).value))}
              class="calm-slider w-full"
            />
          </div>

          <div class="border-t border-white/[0.07] pt-3.5 flex items-center justify-between gap-4">
            <div>
              <p class="text-[13px] text-[#E8EAED]">выгружать модель из VRAM после завершения</p>
              <p class="text-[12px] text-[#9AA0A6] mt-0.5">
                освобождает видеопамять в простое — полезно для видеокарт на 2–4 ГБ
              </p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={appStore.settingsPreview.unloadVramAfterRun}
              aria-label="выгружать модель из VRAM после завершения"
              onclick={() =>
                updateSetting("unloadVramAfterRun", !appStore.settingsPreview.unloadVramAfterRun)}
              class="pixel-switch"
            >
              <span class="pixel-switch-thumb"></span>
            </button>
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
      {:else if activeTab === "recognition"}
        <!-- Recognition settings -->
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 flex flex-col gap-4">
          <div class="flex items-center justify-between gap-4">
            <div>
              <label for="lang-select" class="text-[13px] text-[#E8EAED]">язык речи</label>
              <p class="text-[12px] text-[#9AA0A6] mt-0.5">
                автоопределение подходит для двуязычных митапов с английскими терминами
              </p>
            </div>
            <select
              id="lang-select"
              value={appStore.settingsPreview.language}
              onchange={(e) =>
                updateSetting("language", (e.currentTarget as HTMLSelectElement).value)}
              class="glass-input rounded-[12px] px-3 py-2 text-[13px]"
            >
              {#each languages as lang (lang.code)}
                <option value={lang.code} class="bg-[#131823]">{lang.label}</option>
              {/each}
            </select>
          </div>

          <div class="border-t border-white/[0.07] pt-4 flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <label for="vad-slider" class="text-[13px] text-[#E8EAED]">
                порог детектора речи (VAD)
              </label>
              <span class="font-mono-tabular text-[13px] text-[#A8C7FA]">
                {appStore.settingsPreview.vadThreshold.toFixed(2)}
              </span>
            </div>
            <input
              id="vad-slider"
              type="range"
              min="0.15"
              max="0.85"
              step="0.01"
              value={appStore.settingsPreview.vadThreshold}
              oninput={(e) =>
                updateSetting("vadThreshold", Number((e.currentTarget as HTMLInputElement).value))}
              class="calm-slider w-full"
            />
            <p class="text-[12px] text-[#9AA0A6]">
              ниже — чувствительнее к тихим голосам · выше — строже отсекает фоновый шум
            </p>
          </div>

          <div class="border-t border-white/[0.07] pt-4 flex flex-col gap-2.5">
            <span class="text-[13px] text-[#E8EAED]">режим декодирования</span>
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              {#each [
                { id: "greedy" as DecodeMode, title: "быстрый greedy", desc: "минимальная задержка и максимальный xRT" },
                { id: "beamSearch" as DecodeMode, title: "точный beam search", desc: "аккуратнее на сложных фразах и акцентах" },
              ] as mode (mode.id)}
                <button
                  type="button"
                  onclick={() => updateSetting("decodeMode", mode.id)}
                  class={`rounded-[14px] border p-3.5 text-left calm-transition cursor-pointer ${
                    appStore.settingsPreview.decodeMode === mode.id
                      ? "bg-[#A8C7FA]/12 border-[#A8C7FA]/38"
                      : "bg-white/[0.025] border-white/[0.07] hover:bg-white/[0.05]"
                  }`}
                >
                  <p class="text-[13px] font-medium text-[#E8EAED]">{mode.title}</p>
                  <p class="text-[12px] text-[#9AA0A6] mt-0.5">{mode.desc}</p>
                </button>
              {/each}
            </div>
          </div>
        </div>
      {:else}
        <!-- New `ии и саммари` tab: OpenAI-compatible Local & Cloud AI Provider -->
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 flex flex-col gap-4">
          <!-- Base URL + Quick Preset Chips -->
          <div class="flex flex-col gap-2">
            <label for="ai-base-url" class="text-[12.5px] text-[#E8EAED]">
              адрес api (base url)
            </label>
            <input
              id="ai-base-url"
              type="url"
              spellcheck="false"
              bind:value={aiBaseUrl}
              onblur={() => void saveAiDraft()}
              placeholder="http://127.0.0.1:11434/v1"
              class="glass-input rounded-[12px] px-3.5 py-2 font-mono-tabular text-[13px] placeholder:text-[#9AA0A6]/55"
            />
            <div class="flex flex-wrap items-center gap-1.5 pt-0.5">
              {#each AI_URL_PRESETS as preset (preset.url)}
                {@const isMatch = aiBaseUrl.trim().replace(/\/+$/, "") === preset.url}
                <button
                  type="button"
                  onclick={() => void applyUrlPreset(preset.url)}
                  class={`rounded-full px-3 py-1 text-[11.5px] border calm-transition cursor-pointer ${
                    isMatch
                      ? "bg-[#A8C7FA]/16 border-[#A8C7FA]/38 text-[#A8C7FA]"
                      : "bg-white/[0.04] border-white/[0.09] text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08]"
                  }`}
                >
                  {preset.label}
                </button>
              {/each}
            </div>
          </div>

          <!-- Optional API key -->
          <div class="border-t border-white/[0.07] pt-4 flex flex-col gap-1.5">
            <div class="flex items-center justify-between gap-2">
              <label for="ai-api-key" class="text-[12.5px] text-[#E8EAED]">
                api ключ (необязательно для локальных)
              </label>
              <span class="text-[11px] text-[#9AA0A6]">
                {aiApiKey.trim() ? "заголовок Authorization включён" : "без авторизации"}
              </span>
            </div>
            <div class="relative">
              <input
                id="ai-api-key"
                type={showApiKey ? "text" : "password"}
                autocomplete="off"
                spellcheck="false"
                bind:value={aiApiKey}
                onblur={() => void saveAiDraft()}
                placeholder="оставьте пустым для 127.0.0.1 / ollama / lm studio"
                class="glass-input w-full rounded-[12px] pl-3.5 pr-10 py-2 font-mono-tabular text-[13px] placeholder:font-sans placeholder:text-[#9AA0A6]/55"
              />
              <button
                type="button"
                onclick={() => (showApiKey = !showApiKey)}
                aria-label={showApiKey ? "скрыть ключ" : "показать ключ"}
                class="absolute right-2.5 top-1/2 -translate-y-1/2 h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08] calm-transition cursor-pointer"
              >
                {#if showApiKey}
                  <svg class="h-4 w-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                    <path d="M2.2 8s2.2-4 5.8-4 5.8 4 5.8 4-2.2 4-5.8 4-5.8-4-5.8-4z" />
                    <path d="M3 13L13 3" stroke-linecap="round" />
                  </svg>
                {:else}
                  <svg class="h-4 w-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
                    <path d="M2.2 8s2.2-4 5.8-4 5.8 4 5.8 4-2.2 4-5.8 4-5.8-4-5.8-4z" />
                    <circle cx="8" cy="8" r="1.8" />
                  </svg>
                {/if}
              </button>
            </div>
          </div>

          <!-- Model combo input + Refresh (`GET /models`) + Test Connection -->
          <div class="border-t border-white/[0.07] pt-4 flex flex-col gap-2.5">
            <label for="ai-model-input" class="text-[12.5px] text-[#E8EAED]">модель</label>

            <div class="flex flex-wrap items-center gap-2">
              <div class="relative flex-1 min-w-[220px]">
                <input
                  id="ai-model-input"
                  type="text"
                  spellcheck="false"
                  bind:value={aiModelName}
                  onfocus={() => {
                    if (appStore.aiModels.length > 0) modelDropdownOpen = true;
                  }}
                  onblur={() => {
                    void saveAiDraft();
                    setTimeout(() => {
                      modelDropdownOpen = false;
                    }, 150);
                  }}
                  placeholder="например, qwen2.5:14b или gpt-4o-mini"
                  class="glass-input w-full rounded-[12px] pl-3.5 pr-9 py-2 font-mono-tabular text-[13px] placeholder:font-sans placeholder:text-[#9AA0A6]/55"
                />
                {#if appStore.aiModels.length > 0}
                  <button
                    type="button"
                    aria-label="показать список моделей"
                    onmousedown={(e) => e.preventDefault()}
                    onclick={() => (modelDropdownOpen = !modelDropdownOpen)}
                    class="absolute right-2 top-1/2 -translate-y-1/2 h-7 w-7 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08] calm-transition cursor-pointer"
                  >
                    <svg
                      class={`h-3.5 w-3.5 calm-transition ${modelDropdownOpen ? "rotate-180" : ""}`}
                      viewBox="0 0 16 16"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.5"
                    >
                      <path d="M4.5 6.5L8 10l3.5-3.5" stroke-linecap="round" stroke-linejoin="round" />
                    </svg>
                  </button>
                {/if}

                {#if modelDropdownOpen && filteredAiModels.length > 0}
                  <div
                    class="glass-floating absolute left-0 right-0 mt-1.5 max-h-52 overflow-y-auto rounded-[16px] p-1.5 z-30 flex flex-col gap-0.5"
                  >
                    {#each filteredAiModels as m (m.id)}
                      <button
                        type="button"
                        onmousedown={(e) => e.preventDefault()}
                        onclick={() => void selectAiModel(m.id)}
                        class={`w-full rounded-[10px] px-3 py-1.5 text-left flex items-center justify-between gap-2 calm-transition cursor-pointer ${
                          aiModelName.trim() === m.id
                            ? "bg-[#A8C7FA]/16 text-[#A8C7FA]"
                            : "hover:bg-white/[0.08] text-[#E8EAED]"
                        }`}
                      >
                        <span class="font-mono-tabular text-[12.5px] truncate">{m.id}</span>
                        {#if m.ownedBy}
                          <span class="text-[11px] text-[#9AA0A6] shrink-0">{m.ownedBy}</span>
                        {/if}
                      </button>
                    {/each}
                  </div>
                {/if}
              </div>

              <button
                type="button"
                disabled={appStore.aiModelsLoading || !aiBaseUrl.trim()}
                onclick={handleFetchModels}
                class="glass-chip rounded-full px-3.5 py-2 text-[12px] text-[#E8EAED] disabled:opacity-40 cursor-pointer flex items-center gap-1.5 shrink-0"
              >
                <svg
                  class={`h-3.5 w-3.5 text-[#A8C7FA] ${appStore.aiModelsLoading ? "animate-spin" : ""}`}
                  viewBox="0 0 16 16"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                >
                  <path d="M13 8a5 5 0 11-1.4-3.5" stroke-linecap="round" />
                  <path d="M13 3.2v2.6h-2.6" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span>обновить список</span>
              </button>

              <button
                type="button"
                disabled={appStore.aiTesting || !aiBaseUrl.trim()}
                onclick={handleTestConnection}
                class="glass-btn-tonal rounded-full px-3.5 py-2 text-[12px] font-medium disabled:opacity-40 cursor-pointer shrink-0"
              >
                {appStore.aiTesting ? "проверяем" : "проверить соединение"}
              </button>
            </div>

            <!-- Inline connection test status badge (full readable message, never clipped) -->
            {#if appStore.aiConnectionStatus}
              <div
                class={`rounded-[12px] border px-3 py-2 flex items-start gap-2 text-[12px] leading-snug ${
                  appStore.aiConnectionStatus.ok
                    ? "bg-[#81C995]/[0.09] border-[#81C995]/28 text-[#81C995]"
                    : "bg-[#F28B82]/[0.09] border-[#F28B82]/28 text-[#F28B82]"
                }`}
              >
                <span
                  class="mt-1.5 h-1.5 w-1.5 rounded-full shrink-0"
                  class:bg-[#81C995]={appStore.aiConnectionStatus.ok}
                  class:bg-[#F28B82]={!appStore.aiConnectionStatus.ok}
                ></span>
                <span class="flex-1 whitespace-normal break-words">
                  {appStore.aiConnectionStatus.message}
                  {#if appStore.aiConnectionStatus.latencyMs !== undefined}
                    <span class="font-mono-tabular opacity-80">
                      · {appStore.aiConnectionStatus.latencyMs} мс
                    </span>
                  {/if}
                </span>
              </div>
            {/if}
          </div>
        </div>

        <!-- Default summary temperature & custom system instructions -->
        <div class="rounded-[18px] bg-white/[0.03] border border-white/[0.08] p-4 flex flex-col gap-4">
          <div class="flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <label for="ai-temp-slider" class="text-[13px] text-[#E8EAED]">
                температура саммари
              </label>
              <span class="font-mono-tabular text-[13px] text-[#A8C7FA]">
                {aiTemperature.toFixed(2)}
              </span>
            </div>
            <input
              id="ai-temp-slider"
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={aiTemperature}
              oninput={(e) => {
                aiTemperature = Number((e.currentTarget as HTMLInputElement).value);
              }}
              onchange={() => void saveAiDraft()}
              class="calm-slider w-full"
            />
            <p class="text-[12px] text-[#9AA0A6]">
              ниже — строже к фактам и терминам из расшифровки · выше — более свободные формулировки
            </p>
          </div>

          <div class="border-t border-white/[0.07] pt-4 flex flex-col gap-2.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <label for="ai-sys-instructions" class="text-[13px] text-[#E8EAED]">
                системные инструкции
              </label>
              {#if isCustomSystemPrompt}
                <button
                  type="button"
                  onclick={() => selectSystemPreset("meetup_standard")}
                  class="text-[11.5px] text-[#A8C7FA] hover:underline cursor-pointer"
                >
                  сбросить к стандартному стилю
                </button>
              {/if}
            </div>

            <div class="flex flex-wrap items-center gap-1.5">
              {#each SYSTEM_PROMPT_PRESETS as preset (preset.id)}
                {@const active = !isCustomSystemPrompt && (aiPromptPreset.trim() || "meetup_standard") === preset.id}
                <button
                  type="button"
                  onclick={() => selectSystemPreset(preset.id)}
                  class={`rounded-full px-3 py-1 text-[11.5px] border calm-transition cursor-pointer ${
                    active
                      ? "bg-[#A8C7FA]/16 border-[#A8C7FA]/38 text-[#A8C7FA]"
                      : "bg-white/[0.04] border-white/[0.09] text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.08]"
                  }`}
                >
                  {preset.label}
                </button>
              {/each}
            </div>

            <textarea
              id="ai-sys-instructions"
              rows="3"
              value={isCustomSystemPrompt ? aiPromptPreset : ""}
              oninput={handleCustomInstructionsInput}
              onblur={() => void saveAiDraft()}
              placeholder={`активен стиль: ${activePresetHint} — введите свой текст, чтобы переопределить`}
              class="transcript-selectable glass-input w-full resize-y rounded-[14px] px-3.5 py-2.5 text-[13px] leading-relaxed placeholder:text-[#9AA0A6]/60"
            ></textarea>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}
