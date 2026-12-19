<script lang="ts">
  import {
    exportVocabFile,
    extractErrorMessage,
    importVocabFile,
    pickVocabExportFile,
    pickVocabImportFile,
  } from "../api";
  import { addVocabularySuggestion, findVocabularyConflicts, formatVocabText, parseVocabText, pluralizeTerms } from "../format";
  import { appStore } from "../state.svelte";
  import type { VocabProfile } from "../types";

  type ProfileDraft = { name: string; text: string; enabled: boolean };

  let selectedId = $state<string | null>(null);
  let profileDrafts = $state.raw<Map<string, ProfileDraft>>(new Map());
  let nameDraft = $state("");
  let textDraft = $state("");
  let enabledDraft = $state(true);
  let exporting = $state(false);
  let mutatingProfile = $state(false);
  let editorVersion = 0;
  let presentationVersion = 0;

  let selectedProfile = $derived(
    appStore.vocabProfiles.find((p) => p.id === selectedId) ?? null,
  );

  let draftEntries = $derived(parseVocabText(textDraft));
  let parsedCount = $derived(draftEntries.length);
  let hasCurrentDraft = $derived(selectedProfile !== null && !sameDraft(currentDraft(), savedDraft(selectedProfile)));
  let draftConflicts = $derived(findVocabularyConflicts(draftEntries));

  $effect(() => {
    if (appStore.vocabOpen && selectedId === null && appStore.vocabProfiles.length > 0) {
      selectProfile(appStore.vocabProfiles[0]);
    }
  });

  $effect(() => {
    if (!appStore.vocabOpen) appStore.vocabSuggestion = null;
  });

  function useSuggestion() {
    const suggestion = appStore.vocabSuggestion;
    if (!suggestion || selectedId === null) return;
    const result = addVocabularySuggestion(textDraft, suggestion);
    if (result.status === "conflict") {
      appStore.showToast("это слово или вариант уже относится к другой записи словаря", "info");
      return;
    }
    textDraft = result.text;
    appStore.vocabSuggestion = null;
    appStore.showToast(
      result.status === "present" ? "слово уже в черновике" : "слово добавлено в черновик, сохраните профиль",
      "info",
    );
  }

  function currentDraft(): ProfileDraft {
    return { name: nameDraft, text: textDraft, enabled: enabledDraft };
  }

  function savedDraft(profile: VocabProfile): ProfileDraft {
    return { name: profile.name, text: formatVocabText(profile.entries), enabled: profile.enabled };
  }

  function sameDraft(a: ProfileDraft, b: ProfileDraft): boolean {
    return a.name === b.name && a.text === b.text && a.enabled === b.enabled;
  }

  function updateDraftCache(id: string, value: ProfileDraft | null) {
    const next = new Map(profileDrafts);
    if (value) next.set(id, value);
    else next.delete(id);
    profileDrafts = next;
  }

  function rememberDraft() {
    if (!selectedProfile) return;
    const draft = currentDraft();
    updateDraftCache(selectedProfile.id, sameDraft(draft, savedDraft(selectedProfile)) ? null : draft);
  }

  function loadDraft(id: string, draft: ProfileDraft) {
    editorVersion += 1;
    selectedId = id;
    nameDraft = draft.name;
    textDraft = draft.text;
    enabledDraft = draft.enabled;
  }

  function selectProfile(profile: VocabProfile) {
    if (selectedId === profile.id) return;
    rememberDraft();
    loadDraft(profile.id, profileDrafts.get(profile.id) ?? savedDraft(profile));
  }

  function resetCurrentDraft() {
    if (!selectedProfile || mutatingProfile) return;
    const profile = selectedProfile;
    updateDraftCache(profile.id, null);
    loadDraft(profile.id, savedDraft(profile));
  }

  function startNewProfile() {
    if (selectedId === "") return;
    rememberDraft();
    editorVersion += 1;
    selectedId = "";
    nameDraft = "новый словарь";
    textDraft = "Kubernetes | кубернетес, кубер\nClickHouse | кликхаус";
    enabledDraft = true;
  }

  function closeVocabulary() {
    presentationVersion += 1;
    appStore.vocabOpen = false;
  }

  async function toggleProfileEnabled(profile: VocabProfile) {
    if (mutatingProfile) return;
    mutatingProfile = true;
    try {
      const updated: VocabProfile = { ...profile, enabled: !profile.enabled };
      const saved = await appStore.saveVocabProfile(updated);
      const cached = profileDrafts.get(profile.id);
      if (saved && cached?.enabled === profile.enabled) {
        updateDraftCache(profile.id, { ...cached, enabled: saved.enabled });
      }
      if (saved && selectedId === saved.id && enabledDraft === profile.enabled) {
        enabledDraft = saved.enabled;
      }
    } finally {
      mutatingProfile = false;
    }
  }

  async function handleSave() {
    if (mutatingProfile || selectedId === null) return;
    const origin = editorVersion;
    const view = presentationVersion;
    const original = { id: selectedId, ...currentDraft() };
    mutatingProfile = true;
    try {
      const saved = await appStore.saveVocabProfile({
        id: original.id,
        name: original.name.trim() || "без названия",
        enabled: original.enabled,
        entries: parseVocabText(original.text),
        updatedAt: Math.floor(Date.now() / 1000),
      });
      if (!saved) return;
      const cached = profileDrafts.get(original.id);
      if (cached && sameDraft(cached, original)) updateDraftCache(original.id, null);
      if (editorVersion === origin && selectedId === original.id) {
        if (original.id === "") selectedId = saved.id;
        if (presentationVersion === view && nameDraft === original.name &&
            textDraft === original.text && enabledDraft === original.enabled) {
          loadDraft(saved.id, savedDraft(saved));
        }
      }
      appStore.showToast("словарь сохранён", "success");
    } finally {
      mutatingProfile = false;
    }
  }

  async function handleDelete() {
    if (!selectedId || mutatingProfile) return;
    const id = selectedId;
    const origin = editorVersion;
    const view = presentationVersion;
    const original = { name: nameDraft, text: textDraft, enabled: enabledDraft };
    mutatingProfile = true;
    try {
      if (!(await appStore.removeVocabProfile(id))) return;
      updateDraftCache(id, null);
      if (selectedId !== id) return;
      if (editorVersion !== origin || presentationVersion !== view || nameDraft !== original.name ||
          textDraft !== original.text || enabledDraft !== original.enabled) {
        selectedId = "";
        return;
      }
      if (appStore.vocabProfiles.length > 0) {
        selectProfile(appStore.vocabProfiles[0]);
      } else {
        editorVersion += 1;
        selectedId = null;
        nameDraft = "";
        textDraft = "";
      }
    } finally {
      mutatingProfile = false;
    }
  }

  async function handleImport() {
    const origin = editorVersion;
    const view = presentationVersion;
    const current = () => editorVersion === origin && presentationVersion === view && appStore.vocabOpen;
    try {
      const path = await pickVocabImportFile();
      if (!path || !current()) return;
      const imported = await importVocabFile(path);
      if (!current()) return;
      const formatted = formatVocabText(imported);
      textDraft = textDraft.trim() ? `${textDraft.trim()}\n${formatted}` : formatted;
      appStore.showToast(`добавлено терминов: ${imported.length}`, "success");
    } catch (err) {
      if (current()) appStore.showToast(extractErrorMessage(err), "error");
    }
  }

  async function handleExport() {
    const profile = selectedProfile;
    if (!profile || exporting) return;
    const { id, name } = profile;
    exporting = true;
    try {
      const dest = await pickVocabExportFile(name || "vocabulary");
      if (!dest) return;
      await exportVocabFile(id, dest);
      appStore.showToast("словарь экспортирован", "success");
    } catch (err) {
      appStore.showToast(extractErrorMessage(err), "error");
    } finally {
      exporting = false;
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

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && appStore.vocabOpen) {
      closeVocabulary();
    }
  }}
/>

{#if appStore.vocabOpen}
  <button
    type="button"
    aria-label="закрыть словарь"
    onclick={closeVocabulary}
    class="fixed inset-0 z-40 bg-black/55 cursor-default"
  ></button>

  <div
    role="dialog"
    aria-modal="true"
    aria-label="словарь терминов"
    class="glass-floating fixed left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 z-50 w-[820px] max-w-[94vw] h-[600px] max-h-[86vh] rounded-[24px] flex flex-col overflow-hidden"
  >
    <!-- Header -->
    <div class="flex items-center justify-between px-6 py-4 border-b border-white/[0.08] shrink-0">
      <div>
        <h2 class="font-display text-[16px] font-medium text-[#E8EAED]">словарь терминов</h2>
        <p class="text-[12px] text-[#9AA0A6] mt-0.5">
          бустинг префиксов, фонетическая коррекция и передача канонических терминов в саммари ии
        </p>
      </div>

      <button
        type="button"
        onclick={closeVocabulary}
        aria-label="закрыть"
        class="h-8 w-8 rounded-full flex items-center justify-center text-[#9AA0A6] hover:text-[#E8EAED] hover:bg-white/[0.09] calm-transition cursor-pointer"
      >
        <svg class="h-4 w-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5">
          <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" stroke-linecap="round" />
        </svg>
      </button>
    </div>

    {#if appStore.vocabSuggestion}
      <div class="shrink-0 flex flex-wrap items-center gap-2 border-b border-white/[0.08] px-6 py-2 text-[12px]">
        <p class="min-w-0 flex-1 text-[#E8EAED]">
          для словаря: <span class="text-[#A8C7FA]">{formatVocabText([appStore.vocabSuggestion])}</span>
        </p>
        <button type="button" onclick={useSuggestion} disabled={selectedId === null} class="glass-btn-tonal rounded-full px-3 py-1 disabled:opacity-40">
          добавить в черновик профиля
        </button>
        <button type="button" onclick={() => (appStore.vocabSuggestion = null)} class="rounded-full px-2 py-1 text-[#9AA0A6]">
          убрать
        </button>
      </div>
    {/if}

    <!-- Main split: profile list + editor -->
    <div class="flex-1 min-h-0 grid grid-cols-1 md:grid-cols-[248px_1fr]">
      <!-- Left sidebar: profiles -->
      <div class="border-r border-white/[0.07] p-3.5 flex flex-col gap-2.5 overflow-y-auto">
        <button
          type="button"
          onclick={startNewProfile}
          class="glass-btn-tonal w-full rounded-full py-2 text-[12px] font-medium cursor-pointer flex items-center justify-center gap-1.5"
        >
          <svg class="h-3.5 w-3.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6">
            <path d="M8 3.5v9M3.5 8h9" stroke-linecap="round" />
          </svg>
          <span>новый профиль</span>
        </button>

        <div class="flex flex-col gap-1.5">
          {#each appStore.vocabProfiles as prof (prof.id)}
            {@const isSelected = selectedId === prof.id}
            <div
              class={`rounded-[16px] border px-3 py-2.5 flex items-center justify-between gap-2 calm-transition ${
                isSelected
                  ? "bg-white/[0.09] border-white/[0.18]"
                  : "bg-white/[0.025] border-white/[0.06] hover:bg-white/[0.05]"
              }`}
            >
              <button
                type="button"
                onclick={() => selectProfile(prof)}
                class="min-w-0 flex-1 text-left cursor-pointer"
              >
                <p class="text-[13px] text-[#E8EAED] truncate">{prof.name}</p>
                <p class="font-mono-tabular text-[11px] text-[#9AA0A6]">
                  {pluralizeTerms(prof.entries.length)}
                  {#if isSelected ? hasCurrentDraft : profileDrafts.has(prof.id)}
                    <span class="ml-1 text-[#FDD663]">черновик</span>
                  {/if}
                </p>
              </button>

              <button
                type="button"
                role="switch"
                aria-checked={prof.enabled}
                aria-label={`активировать профиль ${prof.name}`}
                onclick={() => toggleProfileEnabled(prof)}
                disabled={mutatingProfile}
                class="pixel-switch disabled:opacity-40"
              >
                <span class="pixel-switch-thumb"></span>
              </button>
            </div>
          {/each}
        </div>

        <!-- Boost strength slider at bottom of sidebar -->
        <div class="mt-auto pt-3 border-t border-white/[0.07] flex flex-col gap-2 px-1">
          <div class="flex items-center justify-between">
            <label for="boost-slider" class="text-[11.5px] text-[#9AA0A6]">
              сила влияния словаря
            </label>
            <span class="font-mono-tabular text-[11.5px] text-[#A8C7FA]">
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
              class="glass-input flex-1 rounded-[12px] px-3.5 py-2 text-[14px]"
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

          {#if hasCurrentDraft}
            <div class="shrink-0 flex items-center justify-between gap-2 text-[11px] text-[#9AA0A6]">
              <span>черновик сохраняется между профилями до закрытия приложения</span>
              <button type="button" onclick={resetCurrentDraft} disabled={mutatingProfile} class="shrink-0 text-[#A8C7FA] disabled:opacity-40">сбросить правки</button>
            </div>
          {/if}

          {#if draftConflicts.length > 0}
            <details class="shrink-0 rounded-xl border border-[#FDD663]/25 px-3 py-1.5 text-[12px] text-[#FDD663]">
              <summary class="cursor-pointer">неоднозначных вариантов: {draftConflicts.length}</summary>
              <p class="mt-1 text-[11px] text-[#9AA0A6]">одинаковое написание связано с разными терминами, сохранение доступно</p>
              <ul class="mt-1 max-h-20 overflow-y-auto text-[#E8EAED]">
                {#each draftConflicts as conflict (conflict.term)}
                  <li class="break-words">{conflict.term}: {conflict.canonicals.join(", ")}</li>
                {/each}
              </ul>
            </details>
          {/if}

          <textarea
            bind:value={textDraft}
            spellcheck="false"
            placeholder="Orukeet&#10;Tokio | токио&#10;Kubernetes | кубернетес, кубер, к8с"
            class="transcript-selectable glass-input flex-1 min-h-0 w-full resize-none rounded-[18px] p-4 font-mono-tabular text-[13px] leading-relaxed placeholder:text-[#9AA0A6]/50"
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
                  disabled={exporting}
                  title="несохранённые изменения не попадают в файл"
                  class="glass-chip rounded-full px-3.5 py-1.5 text-[12px] text-[#E8EAED] cursor-pointer disabled:opacity-40"
                >
                  экспорт сохранённого
                </button>
                <button
                  type="button"
                  onclick={handleDelete}
                  disabled={mutatingProfile}
                  class="rounded-full px-3.5 py-1.5 text-[12px] text-[#F28B82] hover:bg-[#F28B82]/12 calm-transition cursor-pointer"
                >
                  удалить
                </button>
              {/if}
            </div>

            <button
              type="button"
              onclick={handleSave}
              disabled={mutatingProfile}
              class="glass-btn-primary rounded-full font-medium px-5 py-1.5 text-[13px] cursor-pointer"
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
