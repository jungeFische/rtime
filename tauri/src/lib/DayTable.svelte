<script>
  import { SvelteSet } from 'svelte/reactivity';
  import { dayLabel, formatHm } from './format.js';

  let { view, onedit, onadd } = $props();

  let newestFirst = $state(true);
  const expanded = new SvelteSet();

  const invalid = $derived(new Set(view.invalid.map((r) => `${r.date}#${r.index}`)));
  const days = $derived(newestFirst ? [...view.days].reverse() : view.days);
  const rowsByDay = $derived.by(() => {
    const byDay = new Map();
    for (const row of view.rows) {
      if (!byDay.has(row.date)) byDay.set(row.date, []);
      byDay.get(row.date).push(row);
    }
    return byDay;
  });

  function entries(date) {
    const rows = rowsByDay.get(date) ?? [];
    return newestFirst ? [...rows].reverse() : rows;
  }

  function toggle(date) {
    if (expanded.has(date)) expanded.delete(date);
    else expanded.add(date);
  }

  function expandAll() {
    for (const day of view.days) expanded.add(day.date);
  }
</script>

<div class="toolbar">
  <button onclick={expandAll}>Expand all</button>
  <button onclick={() => expanded.clear()}>Collapse all</button>
  <button onclick={() => (newestFirst = !newestFirst)}>{newestFirst ? 'Newest first' : 'Oldest first'}</button>
</div>

{#if days.length === 0}
  <p class="empty">No entries match the filters.</p>
{:else}
  <div class="table-wrap">
    <table class="days">
      <thead>
        <tr>
          <th class="caret"></th>
          <th>Date / time</th>
          <th>Entries / project</th>
          <th class="num">Total</th>
          <th class="num">Billable</th>
          <th class="num">Break</th>
          <th>Projects / description</th>
          <th class="action"></th>
        </tr>
      </thead>
      <tbody>
        {#each days as day (day.date)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr class="day" class:today={day.date === view.today} onclick={() => toggle(day.date)}>
            <td class="caret">{expanded.has(day.date) ? '▾' : '▸'}</td>
            <td>{dayLabel(day.date)}</td>
            <td>{day.entry_count} {day.entry_count === 1 ? 'entry' : 'entries'}</td>
            <td class="num">{formatHm(day.total_minutes)}</td>
            <td class="num">{formatHm(day.billable_minutes)}</td>
            <td class="num">{day.break_minutes ? formatHm(day.break_minutes) : ''}</td>
            <td class="muted">{day.projects}</td>
            <td class="action">
              <button
                class="icon"
                title="New entry on this day"
                onclick={(e) => {
                  e.stopPropagation();
                  onadd(day.date);
                }}>+</button>
            </td>
          </tr>
          {#if expanded.has(day.date)}
            {#each entries(day.date) as row (row.entry_index)}
              <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
              <tr
                class="entry"
                class:invalid={invalid.has(`${row.date}#${row.entry_index}`)}
                class:nonbillable={!row.billable}
                title="Click to edit"
                onclick={() => onedit({ date: row.date, index: row.entry_index })}
              >
                <td class="caret"></td>
                <td class="time">{row.start}–{row.end_time}</td>
                <td>
                  {row.project || '(no project)'}
                  {#if row.account}<span class="muted"> · {row.account}</span>{/if}
                </td>
                <td class="num">{formatHm(row.net_minutes)}</td>
                <td class="num">{row.billable ? formatHm(row.net_minutes) : '–'}</td>
                <td class="num">{row.break_mins ? `${row.break_mins}min` : ''}</td>
                <td>
                  {row.description}
                  {#each row.tags as tag}<span class="tag">{tag}</span>{/each}
                </td>
                <td class="action"></td>
              </tr>
            {/each}
          {/if}
        {/each}
      </tbody>
    </table>
  </div>
{/if}
