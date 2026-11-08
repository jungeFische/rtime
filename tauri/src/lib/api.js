// Thin wrappers around the Tauri commands in src-tauri/src/main.rs.
// Every call that changes something resolves to the new View.
import { invoke } from '@tauri-apps/api/core';

export const api = {
  current: () => invoke('current'),
  openFile: (path) => invoke('open_file', { path }),
  reload: () => invoke('reload'),
  setFilters: (filters) => invoke('set_filters', { filters }),
  getEntry: (at) => invoke('get_entry', { at }),
  newEntry: (date) => invoke('new_entry', { date }),
  saveEntry: (at, date, entry) => invoke('save_entry', { at, date, entry }),
  deleteEntry: (at) => invoke('delete_entry', { at }),
};
