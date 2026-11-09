<script>
  // Shows the filter state from the view; every change is a backend command
  // that returns the new view, so the rules stay in rtime-core.
  let { view, onfilter } = $props();

  const f = $derived(view.filters);
  const modifier = navigator.platform.startsWith('Mac') ? '⌘' : 'Ctrl';
</script>

<aside class="sidebar">
  <section>
    <h3 class:restricting={f.date !== 'all'}>Date range</h3>
    <label class="radio">
      <input type="radio" name="date" checked={f.date === 'all'} onchange={() => onfilter((a) => a.setDateRange('all'))} />
      All
    </label>
    {#each [['month', view.labels.month, 'month'], ['week', view.labels.week, 'week']] as [range, text, unit]}
      <div class="period">
        <label class="radio">
          <input type="radio" name="date" checked={f.date === range} onchange={() => onfilter((a) => a.setDateRange(range))} />
          {text}
        </label>
        <button class="step" title="Previous {unit}" onclick={() => onfilter((a) => a.stepPeriod(range, -1))}>‹</button>
        <button class="step" title="Next {unit}" onclick={() => onfilter((a) => a.stepPeriod(range, 1))}>›</button>
      </div>
    {/each}
    <label class="radio">
      <input type="radio" name="date" checked={f.date === 'today'} onchange={() => onfilter((a) => a.setDateRange('today'))} />
      Today
    </label>
  </section>

  <section>
    <h3 class:restricting={f.billable !== 'all'}>Billable</h3>
    {#each [['all', 'All'], ['billable', 'Billable'], ['nonbillable', 'Non-billable']] as [value, text]}
      <label class="radio">
        <input type="radio" name="billable" checked={f.billable === value} onchange={() => onfilter((a) => a.setBillable(value))} />
        {text}
      </label>
    {/each}
  </section>

  <!-- Like the radios above: "All" or one value. Cmd/Ctrl-click adds or
       removes a value, so several can be shown together. -->
  {#each view.sections as section (section.facet)}
    {@const count = section.values.filter((v) => v.active).length}
    <section>
      <h3 class:restricting={section.restricting}>
        {section.title}
        {#if section.restricting}<span class="count">{count}/{section.values.length}</span>{/if}
      </h3>
      <label class="radio">
        <input
          type="radio"
          checked={!section.restricting}
          onclick={(e) => {
            e.preventDefault();
            onfilter((a) => a.showAll(section.facet));
          }}
        />
        All
      </label>
      {#each section.values as value (value.name)}
        <label class="radio value" title="Click: only this · {modifier}-click: add or remove">
          <input
            type="radio"
            checked={section.restricting && value.active}
            onclick={(e) => {
              e.preventDefault();
              const add = e.metaKey || e.ctrlKey;
              onfilter((a) => (add ? a.toggleValue(section.facet, value.name) : a.showOnly(section.facet, value.name)));
            }}
          />
          <span class:none={value.name === ''}>{value.label}</span>
        </label>
      {/each}
    </section>
  {/each}

  <button class="reset" onclick={() => onfilter((a) => a.resetFilters())}>Reset filters</button>
</aside>
