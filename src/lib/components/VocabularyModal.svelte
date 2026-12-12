<script lang="ts">
  import {
    exportVocabFile,
    extractErrorMessage,
    importVocabFile,
    pickVocabExportFile,
    pickVocabImportFile,
  } from "../api";
  import { formatVocabText, parseVocabText } from "../format";
  import { appStore } from "../state.svelte";
  import type { VocabProfile } from "../types";

  let selectedId = $state<string | null>(null);
  let nameDraft = $state("");
  let textDraft = $state("");
  let enabledDraft = $state(true);

  let selectedProfile = $derived(
    appStore.vocabProfiles.find((p) => p.id === selectedId) ?? null,
  );

  let parsedCount = $derived(parseVocabText(textDraft).length);

  $effect(() => {
    if (appStore.vocabOpen && !selectedId && appStore.vocabProfiles.length > 0) {
      selectProfile(appStore.vocabProfiles[0]);
    }
  });

  function selectProfile(profile: VocabProfile) {
    selectedId = profile.id;
    nameDraft = profile.name;
    textDraft = formatVocabText(profile.entries);
    enabledDraft = profile.enabled;
  }

  function startNewProfile() {
    selectedId = "";
    nameDraft = "новый словарь";
    textDraft = "Kubernetes | кубернетес, кубер\nClickHouse | кликхаус";
    enabledDraft = true;
  }

  async function toggleProfileEnabled(profile: VocabProfile) {
    const updated: VocabProfile = { ...profile, enabled: !profile.enabled };
    const saved = await appStore.saveVocabProfile(updated);
    if (saved && selectedId === saved.id) {
      enabledDraft = saved.enabled;
    }
  }

  async function handleSave() {
    const trimmedName = nameDraft.trim() || "без названия";
    const entries = parseVocabText(textDraft);
    const saved = await appStore.saveVocabProfile({
      id: selectedId ?? "",
      name: trimmedName,
      enabled: enabledDraft,
      entries,
      updatedAt: Math.floor(Date.now() / 1000),
    });
    if (saved) {
      selectProfile(saved);
      appStore.showToast("словарь сохранён", "success");
    }
  }

  async function handleDelete() {
    if (!selectedId) return;
    const toDelete = selectedId;
    await appStore.removeVocabProfile(toDelete);
    if (appStore.vocabProfiles.length > 0) {
      selectProfile(appStore.vocabProfiles[0]);
    } else {
      selectedId = null;
      nameDraft = "";
      textDraft = "";
    }
  }

  async function handleImport() {
    try {
      const path = await pickVocabImportFile();
      if (!path) return;
      const imported = await importVocabFile(path);
      const formatted = formatVocabText(imported);
      textDraft = textDraft.trim() ? `${textDraft.trim()}\n${formatted}` : formatted;
      appStore.showToast(`добавлено терминов: ${imported.length}`, "success");
    } catch (err) {
      appStore.showToast(extractErrorMessage(err), "error");
    }
  }

  async function handleExport() {
    if (!selectedId) return;
    try {
      const dest = await pickVocabExportFile(nameDraft || "vocabulary");
      if (!dest) return;
      await handleSave();
      await exportVocabFile(selectedId, dest);
      appStore.showToast("словарь экспортирован", "success");
    } catch (err) {
      appStore.showToast(extractErrorMessage(err), "error");
    }
  }

  function handleBoostChange(ev: Event) {
    const val = Number((ev.currentTarget as HTMLInputElement).value);
    void appStore.persistSettings({
      ...appStore.settings,
      vocabBoostStrength: val,
    });
  }
</script>

{#if appStore.vocabOpen}
  <button
    type="button"
    aria-label="закрыть словарь"
    onclick={() => (appStore.vocabOpen = false)}
    class="fixed inset-0 z-40 bg-black/50 cursor-default"
  ></button>

  <div
    role="dialog"
    aria-modal="true"
    aria-label="словарь терминов"
    class="glass-floating fixed left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 z-50 w-[820px] max-w-[94vw] h-[600px] max-h-[86vh] rounded-3xl flex flex-col overflow-hidden"
  >
    <!-- Header -->
    <div class="flex items-center justify-between px-6 py-4 border-b border-white/[0.08] shrink-0">
      <div>
        <h2 class="font-display text-[16px] font-medium text-[#E8EAED]">словарь терминов</h2>
        <p class="text-[12px] text-[#9AA0A6] mt-0.5">
          бустинг префиксов и фонетическая коррекция технических терминов с сохранением регистра
        </p>
      </div>

      <button
        type="button"
        onclick={() => (appStore.vocabOpen = false)}
        aria-label="закрыть"
        class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/10 calm-transition cursor-pointer"
      >
        ×
      </button>
    </div>

    <!-- Main split: profile list + editor -->
    <div class="flex-1 min-h-0 grid grid-cols-1 md:grid-cols-[240px_1fr]">
      <!-- Left sidebar: profiles -->
      <div class="border-r border-white/[0.07] p-3.5 flex flex-col gap-2 overflow-y-auto">
        <button
          type="button"
          onclick={startNewProfile}
          class="w-full rounded-full bg-[#A8C7FA]/16 border border-[#A8C7FA]/35 py-2 text-[12px] text-[#A8C7FA] hover:bg-[#A8C7FA]/25 calm-transition cursor-pointer"
        >
          + новый профиль
        </button>

        <div class="flex flex-col gap-1.5 mt-1">
          {#each appStore.vocabProfiles as prof (prof.id)}
            {@const isSelected = selectedId === prof.id}
            <div
              class={`rounded-2xl border px-3 py-2.5 flex items-center justify-between gap-2 calm-transition ${
                isSelected
                  ? "bg-white/[0.1] border-white/20"
                  : "bg-white/[0.03] border-white/[0.06]"
              }`}
            >
              <button
                type="button"
                onclick={() => selectProfile(prof)}
                class="min-w-0 flex-1 text-left cursor-pointer"
              >
                <p class="text-[13px] text-[#E8EAED] truncate">{prof.name}</p>
                <p class="font-mono-tabular text-[11px] text-[#9AA0A6]">
                  {prof.entries.length} терм.
                </p>
              </button>

              <input
                type="checkbox"
                checked={prof.enabled}
                onchange={() => toggleProfileEnabled(prof)}
                title="активировать профиль"
                class="h-4 w-4 accent-[#A8C7FA] cursor-pointer shrink-0"
              />
            </div>
          {/each}
        </div>

        <!-- Boost strength slider at bottom of sidebar -->
        <div class="mt-auto pt-3 border-t border-white/[0.07] flex flex-col gap-2 px-1">
          <div class="flex items-center justify-between">
            <label for="boost-slider" class="text-[11px] text-[#9AA0A6]">
              сила влияния словаря
            </label>
            <span class="font-mono-tabular text-[11px] text-[#A8C7FA]">
              {Math.round(appStore.settings.vocabBoostStrength * 100)}%
            </span>
          </div>
          <input
            id="boost-slider"
            type="range"
            min="0"
            max="1"
            step="0.05"
            value={appStore.settings.vocabBoostStrength}
            oninput={handleBoostChange}
            class="calm-slider w-full"
          />
        </div>
      </div>

      <!-- Right editor -->
      <div class="p-5 flex flex-col gap-3.5 min-h-0">
        {#if selectedId !== null}
          <div class="flex items-center gap-3">
            <input
              type="text"
              bind:value={nameDraft}
              placeholder="название профиля"
              class="flex-1 rounded-xl bg-white/[0.06] border border-white/10 px-3.5 py-2 text-[14px] text-[#E8EAED] outline-none focus:border-[#A8C7FA]/50"
            />
            <span class="font-mono-tabular text-[12px] text-[#9AA0A6] shrink-0">
              терминов: {parsedCount}
            </span>
          </div>

          <p class="text-[12px] text-[#9AA0A6] leading-relaxed">
            один термин на строку · для фонетических синонимов используйте разделитель
            <span class="font-mono-tabular text-[#E8EAED]">|</span>
            — например:
            <span class="font-mono-tabular text-[#A8C7FA]">Kubernetes | кубернетес, кубер, к8с</span>
          </p>

          <textarea
            bind:value={textDraft}
            spellcheck="false"
            placeholder="Orukeet&#10;Tokio | токио&#10;Kubernetes | кубернетес, кубер, к8с"
            class="transcript-selectable flex-1 min-h-0 w-full resize-none rounded-2xl bg-white/[0.04] border border-white/10 p-4 font-mono-tabular text-[13px] leading-relaxed text-[#E8EAED] placeholder:text-[#9AA0A6]/50 focus:border-[#A8C7FA]/50 outline-none"
          ></textarea>

          <div class="flex items-center justify-between gap-2 pt-1">
            <div class="flex items-center gap-2">
              <button
                type="button"
                onclick={handleImport}
                class="glass-chip rounded-full px-3.5 py-1.5 text-[12px] text-[#E8EAED] cursor-pointer"
              >
                импорт
              </button>
              {#if selectedProfile}
                <button
                  type="button"
                  onclick={handleExport}
                  class="glass-chip rounded-full px-3.5 py-1.5 text-[12px] text-[#E8EAED] cursor-pointer"
                >
                  экспорт
                </button>
                <button
                  type="button"
                  onclick={handleDelete}
                  class="rounded-full px-3.5 py-1.5 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/12 calm-transition cursor-pointer"
                >
                  удалить
                </button>
              {/if}
            </div>

            <button
              type="button"
              onclick={handleSave}
              class="rounded-full bg-[#A8C7FA] text-[#0B0E14] font-medium px-5 py-1.5 text-[13px] hover:bg-[#bdd5fc] calm-transition cursor-pointer"
            >
              сохранить
            </button>
          </div>
        {:else}
          <div class="flex-1 flex flex-col items-center justify-center text-center text-[#9AA0A6] text-[13px]">
            выберите профиль слева или создайте новый словарь
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}
