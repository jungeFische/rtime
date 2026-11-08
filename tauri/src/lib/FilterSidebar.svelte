<script>
  import { addDays, addMonths, monthLabel, weekLabel, NO_VALUE, NONE_LABEL } from './format.js';

  let { view, onchange, onreset } = $props();

  const f = $derived(view.filters);
  const set = (patch) => onchange({ ...f, ...patch });

  const withNone = (names, missing) => (missing ? [...names, NO_VALUE] : names);
  const facets = $derived([
    { key: 'accounts', title: 'Accounts', names: withNone(view.names.accounts, view.missing.account) },
    { key: 'projects', title: 'Projects', names: withNone(view.names.projects, view.missing.project) },
    { key: 'tags', title: 'Tags', names: withNone(view.names.tags, view.missing.tags) },
  ]);

  const activeCount = (key, names) => names.filter((n) => f[key].includes(n)).length;

  function toggle(key, name) {
    const active = new Set(f[key]);
    if (active.has(name)) active.delete(name);
    else active.add(name);
    set({ [key]: [...active] });
  }

  /** Keep only `name`; if it already is the only one, enable the whole section. */
  function only(key, name, names) {
    const isOnly = activeCount(key, names) === 1 && f[key].includes(name);
    set({ [key]: isOnly ? [...names, NO_VALUE] : [name] });
  }

  const label = (key, name) => (name === NO_VALUE ? NONE_LABEL[key] : name);
</script>

<aside class="sidebar">
  <section>
    <h3 class:restricting={f.date !== 'all'}>Date range</h3>
    <label class="radio">
      <input type="radio" name="date" checked={f.date === 'all'} onchange={() => set({ date: 'all' })} />
      All
    </label>
    <div class="period">
      <label class="radio">
        <input type="radio" name="date" checked={f.date === 'month'} onchange={() => set({ date: 'month' })} />
        {monthLabel(f.month)}
      </label>
      <button class="step" title="Previous month" onclick={() => set({ date: 'month', month: addMonths(f.month, -1) })}>‹</button>
      <button class="step" title="Next month" onclick={() => set({ date: 'month', month: addMonths(f.month, 1) })}>›</button>
    </div>
    <div class="period">
      <label class="radio">
        <input type="radio" name="date" checked={f.date === 'week'} onchange={() => set({ date: 'week' })} />
        {weekLabel(f.week)}
      </label>
      <button class="step" title="Previous week" onclick={() => set({ date: 'week', week: addDays(f.week, -7) })}>‹</button>
      <button class="step" title="Next week" onclick={() => set({ date: 'week', week: addDays(f.week, 7) })}>›</button>
    </div>
    <label class="radio">
      <input type="radio" name="date" checked={f.date === 'today'} onchange={() => set({ date: 'today' })} />
      Today
    </label>
  </section>

  <section>
    <h3 class:restricting={f.billable !== 'all'}>Billable</h3>
    {#each [['all', 'All'], ['billable', 'Billable'], ['nonbillable', 'Non-billable']] as [value, text]}
      <label class="radio">
        <input type="radio" name="billable" checked={f.billable === value} onchange={() => set({ billable: value })} />
        {text}
      </label>
    {/each}
  </section>

  {#each facets as facet (facet.key)}
    {@const count = activeCount(facet.key, facet.names)}
    <section>
      <h3 class:restricting={count < facet.names.length}>
        {facet.title}
        {#if count < facet.names.length}<span class="count">{count}/{facet.names.length}</span>{/if}
      </h3>
      {#each facet.names as name (name)}
        <div class="value">
          <label>
            <input type="checkbox" checked={f[facet.key].includes(name)} onchange={() => toggle(facet.key, name)} />
            <span class:none={name === NO_VALUE}>{label(facet.key, name)}</span>
          </label>
          <button class="only" title="Show only this" onclick={() => only(facet.key, name, facet.names)}>only</button>
        </div>
      {/each}
    </section>
  {/each}

  <button class="reset" onclick={onreset}>Reset filters</button>
</aside>
