<script lang="ts">
  import { appStore } from "../state.svelte";
  let { disabled }: { disabled: boolean } = $props();
</script>

<fieldset class="flex flex-wrap items-center gap-2" {disabled}>
  <legend class="sr-only">модели распознавания для дополнительных прогонов</legend>
  {#if appStore.activeProject?.summary.modelName}
    <span class="max-w-56 truncate text-[12px] text-[#9AA0A6]" title={appStore.activeProject.summary.modelName}>
      прогон 1 · {appStore.activeProject.summary.modelName}
    </span>
  {/if}
  {#each appStore.plannedPassModels as selected, index (index)}
    <label class="inline-flex items-center gap-1.5 text-[12px] text-[#9AA0A6]">
      прогон {index + 2}
      <select
        class="glass-input max-w-48 rounded-lg px-2 py-1 text-[12px] text-[#E8EAED]"
        value={selected ?? ""}
        onchange={(event) => appStore.setPassModel(index, event.currentTarget.value || null)}
      >
        <option value="">из настроек</option>
        {#if selected && !appStore.asrModels.some((model) => model.id === selected)}
          <option value={selected}>недоступна: {selected}</option>
        {/if}
        {#each appStore.asrModels as model (model.id)}
          <option value={model.id}>{model.fileName}</option>
        {/each}
      </select>
    </label>
  {/each}
</fieldset>
