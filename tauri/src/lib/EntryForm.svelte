<script>
  let { form, names, error, onsave, ondelete, oncancel } = $props();

  // The dialog edits its own copy; it is created fresh for every opened entry.
  // svelte-ignore state_referenced_locally
  let date = $state(form.date);
  // svelte-ignore state_referenced_locally
  let draft = $state({
    ...form.entry,
    end: form.entry.end ?? '',
    tags: form.entry.tags.join(', '),
  });
  let confirmDelete = $state(false);

  function submit(event) {
    event.preventDefault();
    onsave(date, {
      project: draft.project.trim(),
      account: draft.account.trim(),
      start: draft.start,
      end: draft.end || null,
      break: Number(draft.break) || 0,
      billable: draft.billable,
      description: draft.description.trim(),
      tags: draft.tags
        .split(',')
        .map((t) => t.trim())
        .filter(Boolean),
    });
  }

  function onkeydown(event) {
    if (event.key === 'Escape') oncancel();
  }
</script>

<svelte:window {onkeydown} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && oncancel()}>
  <form class="dialog" onsubmit={submit}>
    <h2>{form.at ? 'Edit entry' : 'New entry'}</h2>
    {#if error}<p class="form-error">{error}</p>{/if}

    <div class="grid">
      <label>Date <input type="date" bind:value={date} required /></label>
      <label>Start <input type="time" bind:value={draft.start} required /></label>
      <label>End <input type="time" bind:value={draft.end} title="Leave empty for an open entry" /></label>
      <label>Break (min) <input type="number" min="0" step="5" bind:value={draft.break} /></label>
      <label>Project <input list="known-projects" bind:value={draft.project} /></label>
      <label>Account <input list="known-accounts" bind:value={draft.account} /></label>
      <label class="wide">Description <input bind:value={draft.description} /></label>
      <label class="wide">Tags <input bind:value={draft.tags} placeholder="comma separated, e.g. dev, meeting" /></label>
      <label class="check"><input type="checkbox" bind:checked={draft.billable} /> Billable</label>
    </div>

    <datalist id="known-projects">
      {#each names.projects as name}<option value={name}></option>{/each}
    </datalist>
    <datalist id="known-accounts">
      {#each names.accounts as name}<option value={name}></option>{/each}
    </datalist>
    {#if names.tags.length}
      <p class="hint">Known tags: {names.tags.join(', ')}</p>
    {/if}

    <footer>
      {#if form.at}
        {#if confirmDelete}
          <button type="button" class="danger" onclick={ondelete}>Really delete?</button>
        {:else}
          <button type="button" class="danger-subtle" onclick={() => (confirmDelete = true)}>Delete</button>
        {/if}
      {/if}
      <span class="spacer"></span>
      <button type="button" onclick={oncancel}>Cancel</button>
      <button type="submit" class="primary">Save</button>
    </footer>
  </form>
</div>
