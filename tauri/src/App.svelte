<script>
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { open } from '@tauri-apps/plugin-dialog';
  import { api } from './lib/api.js';
  import { formatHm, NO_VALUE } from './lib/format.js';
  import FilterSidebar from './lib/FilterSidebar.svelte';
  import DayTable from './lib/DayTable.svelte';
  import AccountTable from './lib/AccountTable.svelte';
  import EntryForm from './lib/EntryForm.svelte';

  let view = $state(null);
  let loaded = $state(false);
  let error = $state('');
  let notice = $state('');
  let mode = $state('days'); // 'days' | 'accounts'
  let form = $state(null); // { at, date, entry } while the entry dialog is open
  let pendingReload = false;

  /** Show the view a command resolves to, or its error. */
  async function apply(promise) {
    try {
      view = await promise;
      error = '';
      return true;
    } catch (e) {
      error = String(e);
      return false;
    }
  }

  onMount(() => {
    apply(api.current()).then(() => (loaded = true));
    const unlisten = listen('file-changed', () => {
      if (form) {
        pendingReload = true;
        notice = 'The file changed on disk. It reloads when you close the form.';
      } else {
        reloadFromDisk();
      }
    });
    return () => unlisten.then((stop) => stop());
  });

  async function reloadFromDisk() {
    pendingReload = false;
    if (await apply(api.reload())) notice = 'Reloaded after an external change.';
  }

  async function openDialog() {
    const path = await open({
      multiple: false,
      directory: false,
      filters: [{ name: 'Timesheet', extensions: ['yaml', 'yml'] }],
    });
    if (path) {
      notice = '';
      await apply(api.openFile(path));
    }
  }

  const totals = $derived.by(() => {
    if (!view) return null;
    let total = 0;
    let billable = 0;
    for (const day of view.days) {
      total += day.total_minutes;
      billable += day.billable_minutes;
    }
    return { total, billable, hidden: view.total_entries - view.rows.length };
  });

  const setFilters = (filters) => apply(api.setFilters(filters));

  function resetFilters() {
    const all = (names) => [...names, NO_VALUE];
    setFilters({
      ...view.filters,
      date: 'all',
      billable: 'all',
      accounts: all(view.names.accounts),
      projects: all(view.names.projects),
      tags: all(view.names.tags),
    });
  }

  /** Account view → day view with only that account, like Enter in the TUI. */
  function showAccount(account) {
    setFilters({ ...view.filters, accounts: [account] });
    mode = 'days';
  }

  async function editEntry(at) {
    try {
      form = { at, date: at.date, entry: await api.getEntry(at) };
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  async function addEntry(date = view.today) {
    try {
      form = { at: null, date, entry: await api.newEntry(date) };
      error = '';
    } catch (e) {
      error = String(e);
    }
  }

  async function closeForm() {
    form = null;
    error = '';
    if (pendingReload) await reloadFromDisk();
  }

  async function saveForm(date, entry) {
    if (await apply(api.saveEntry(form.at, date, entry))) await closeForm();
  }

  async function deleteForm() {
    if (await apply(api.deleteEntry(form.at))) await closeForm();
  }
</script>

<div class="shell">
  <header class="topbar">
    <strong class="brand">rtime</strong>
    <span class="path" title={view?.path}>{view?.path ?? 'No timesheet open'}</span>
    <span class="spacer"></span>
    {#if view}
      <div class="segmented" role="group" aria-label="View">
        <button class:active={mode === 'days'} onclick={() => (mode = 'days')}>Days</button>
        <button class:active={mode === 'accounts'} onclick={() => (mode = 'accounts')}>Accounts</button>
      </div>
      <button onclick={reloadFromDisk} title="Read the file again">Reload</button>
      <button class="primary" onclick={() => addEntry()}>New entry</button>
    {/if}
    <button onclick={openDialog}>Open…</button>
  </header>

  {#if error && !form}
    <div class="banner error">
      <span>{error}</span>
      <button class="link" onclick={() => (error = '')}>Dismiss</button>
    </div>
  {/if}
  {#if notice}
    <div class="banner info">
      <span>{notice}</span>
      <button class="link" onclick={() => (notice = '')}>Dismiss</button>
    </div>
  {/if}

  {#if view}
    <div class="body">
      <FilterSidebar {view} onchange={setFilters} onreset={resetFilters} />
      <main>
        <div class="summary">
          <span>Total <b>{formatHm(totals.total)}</b></span>
          <span>Billable <b>{formatHm(totals.billable)}</b></span>
          <span>Non-billable <b>{formatHm(totals.total - totals.billable)}</b></span>
          {#if totals.hidden > 0}
            <span class="badge" title="Some entries are hidden by filters">
              Filtered · {totals.hidden} hidden
            </span>
            <button class="link" onclick={resetFilters}>Reset</button>
          {/if}
        </div>
        {#if mode === 'days'}
          <DayTable {view} onedit={editEntry} onadd={addEntry} />
        {:else}
          <AccountTable {view} onselect={showAccount} />
        {/if}
      </main>
    </div>
    {#if view.warnings.length}
      <footer class="warnings">
        <b>{view.warnings.length} overlap{view.warnings.length === 1 ? '' : 's'}</b>
        <ul>
          {#each view.warnings as warning}<li>{warning}</li>{/each}
        </ul>
      </footer>
    {/if}
  {:else if loaded}
    <div class="welcome">
      <h1>rtime</h1>
      <p>Open a timesheet YAML file to get started.</p>
      <button class="primary" onclick={openDialog}>Open timesheet…</button>
    </div>
  {/if}
</div>

{#if form && view}
  <EntryForm
    {form}
    names={view.names}
    {error}
    onsave={saveForm}
    ondelete={deleteForm}
    oncancel={closeForm}
  />
{/if}
