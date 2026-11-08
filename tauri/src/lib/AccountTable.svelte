<script>
  import { formatHm, NO_VALUE } from './format.js';

  let { view, onselect } = $props();
</script>

{#if view.accounts.length === 0}
  <p class="empty">No entries match the filters.</p>
{:else}
  <div class="table-wrap">
    <table class="accounts">
      <thead>
        <tr>
          <th>Account</th>
          <th class="num">Entries</th>
          <th class="num">Total</th>
          <th class="num">Billable</th>
          <th>Projects</th>
        </tr>
      </thead>
      <tbody>
        {#each view.accounts as account (account.account)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <tr title="Show this account's entries" onclick={() => onselect(account.account)}>
            <td class:muted={account.account === NO_VALUE}>
              {account.account === NO_VALUE ? '(no account)' : account.account}
            </td>
            <td class="num">{account.entry_count}</td>
            <td class="num">{formatHm(account.total_minutes)}</td>
            <td class="num">{formatHm(account.billable_minutes)}</td>
            <td class="muted">{account.projects}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}
