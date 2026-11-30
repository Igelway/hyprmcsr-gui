<script lang="ts">
  import { createEventDispatcher } from "svelte";

  export let checked = false;
  export let label = "";
  export let hint = "";
  export let disabled = false;

  const dispatch = createEventDispatcher<{ change: boolean }>();

  function toggle() {
    if (disabled) return;
    checked = !checked;
    dispatch("change", checked);
  }
</script>

<label class="switch-field" class:disabled>
  <span class="switch-copy">
    <span class="switch-label">{label}</span>
    {#if hint}<span class="switch-hint">{hint}</span>{/if}
  </span>
  <button
    type="button"
    class="switch"
    class:on={checked}
    role="switch"
    aria-checked={checked}
    aria-label={label}
    {disabled}
    on:click={toggle}
  >
    <span class="switch-knob"></span>
  </button>
</label>
