// Thin wrappers around the Tauri commands in src-tauri/src/main.rs.
// Every call that changes something resolves to the new View.
import { invoke } from '@tauri-apps/api/core';

export const api = {
  current: () => invoke('current'),
  openFile: (path) => invoke('open_file', { path }),
  reload: () => invoke('reload'),

  // Filters; the rules live in rtime-core. `range`: all|month|week|today,
  // `billable`: all|billable|nonbillable, `facet`: account|project|tag.
  setDateRange: (range) => invoke('set_date_range', { range }),
  stepPeriod: (range, delta) => invoke('step_period', { range, delta }),
  setBillable: (billable) => invoke('set_billable', { billable }),
  toggleValue: (facet, name) => invoke('toggle_value', { facet, name }),
  isolateValue: (facet, name) => invoke('isolate_value', { facet, name }),
  resetFilters: () => invoke('reset_filters'),
  showAccount: (account) => invoke('show_account', { account }),

  getEntry: (at) => invoke('get_entry', { at }),
  newEntry: (date) => invoke('new_entry', { date }),
  saveEntry: (at, date, entry) => invoke('save_entry', { at, date, entry }),
  deleteEntry: (at) => invoke('delete_entry', { at }),
};
