# Technical Design Document: Full Creation Flow for `rtime`

> **Status: implemented.** This document describes the original design for the `'n'` creation flow. Subsequent commits extended it with default seeding from the last entry (`edit::last_entry_defaults`) and a **Date** field as the first step (implicit day creation). The TUI now uses a single accordion table (no drill-in view); confirming a date expands that day inline via `select_collapsed_entry`. External editor is bound to `E` (lowercase `e` expands all days). See [usage.md](usage.md) for the current user-facing behaviour.

## 1. Executive Summary

`rtime`'s current `'n'` key handler inserts a skeletal `TimeEntry` immediately into the live YAML model and leaves the user to discover the entry and press `Enter` to edit it. This document designs a **Full Creation Flow** that opens the full field-by-field edit UI immediately upon pressing `'n'`, reusing 100% of the existing `EditWidget` machinery, and only committing the entry to the model when the user completes the flow — giving clean rollback semantics on `Esc`.

---

## 2. State Machine Analysis

### 2.1 Current State Topology

There is no top-level `enum AppMode`. State is held in the `App` struct, with `app.edit: Option<EditState>` acting as the single bifurcation point:

```
Normal Mode  (app.edit == None)
     │
     │  'n' pressed  (currently: add_entry → dirty=true, no widget)
     │  Enter on row (start_edit)
     ↓
Edit Mode    (app.edit == Some(EditState { date, entry_index, field, widget }))
     │
     │  Esc → cancel_edit (sets edit = None)
     │  Tab → commit_edit_field(Next) → next field or wrap to Start
     │  Enter → commit_edit_field(Stay) → same field
     ↓
Normal Mode  (app.edit == None)
```

### 2.2 Proposed Extension: `creating` flag on `EditState`

The architectural guidance is correct: **do not introduce a new top-level state enum**. Instead, extend `EditState` with a `creating: bool` flag. This is the minimal, idiomatic change that keeps the bifurcation point (`app.edit.is_some()`) intact, reuses all `EditWidget` code and key-handling paths, and adds one narrow behaviour difference: **Esc discards the entry; Tab past `Tags` finalises it**.

```
Normal Mode  (app.edit == None)
     │
     │  'n' pressed → add_entry_and_start_edit(date)
     │     • Insert default TimeEntry into model  [dirty stays false]
     │     • Open EditState { creating: true, field: Start, … }
     ↓
Creation Mode  (app.edit == Some(EditState { creating: true, … }))
     │
     │  Esc              → cancel_edit: removes draft entry from model
     │  Tab (not Tags)   → commit field, advance to next field  [dirty stays false]
     │  Enter            → commit field, stay on same field     [dirty stays false]
     │  Tab from Tags    → commit Tags, set dirty=true, edit=None  ← FINALISE
     ↓
Normal Mode  (app.edit == None, entry persists, dirty=true)

     ── Edit Mode (creating: false) is completely unchanged ──
```

**Why not a new enum variant?** A `CreatingEntry` variant on a top-level enum would require duplicating or re-routing all of `handle_edit_key`, `draw_edit_overlay`, and `commit_edit_field` — exactly the duplication the goals warn against. A single `bool` field threads through the existing path with surgical additions only at the three points where creation differs from editing.

---

## 3. Codebase Impact

### 3.1 `src/tui/state.rs` — Primary target (5 changes)

| Location | Change |
|---|---|
| `EditState` struct | Add `pub(crate) creating: bool` |
| `add_entry()` | Superseded — inline logic into new `add_entry_and_start_edit()` |
| New `add_entry_and_start_edit()` | Insert entry, do **not** set `dirty`, open `EditState { creating: true, field: Start }` |
| `cancel_edit()` | If `creating`, surgically remove draft entry from `file.days`, call `refresh_metadata` + `recompute` |
| `commit_edit_field()` | (a) propagate `creating` flag to next `EditState`; (b) skip `dirty=true` when `creating`; (c) finalise when `creating && field==Tags && dir==Next` |

### 3.2 `src/tui/input.rs` — 1-line change

The `'n'` key handler calls `app.add_entry(date)`. Replace with `app.add_entry_and_start_edit(date)`.

### 3.3 `src/tui/draw.rs` — Cosmetic/UX only

`draw_edit_overlay` (currently around line 371) renders hints such as `"Esc = cancel"`. When `app.edit.as_ref().map_or(false, |e| e.creating)`:

- **Title bar**: show `"Creating Entry"` instead of the field label alone.
- **Esc hint**: change to `"Esc = discard & cancel"`.
- **Tab hint on Tags field**: change to `"Tab = finish & save"`.

These are read-only queries on `EditState`; zero structural change to the renderer.

### 3.4 `src/model.rs` — No change required

`TimeEntry` and `save_timesheet` are untouched.

### 3.5 `src/edit.rs` — No change required

`build_list_items`, `collect_entry_metadata`, and tag utilities are already fully reused by `EditWidget::for_field`. No duplication needed.

### 3.6 `src/tui/mod.rs` — 1-line change (pub re-export)

If `add_entry` is currently part of any public surface visible to `input.rs`, update the re-export. (Given both live in `pub(crate)`, this is likely a non-issue.)

---

## 4. Component Reuse Plan

The `EditWidget::ListSelect` and `EditWidget::TagSelect` widgets are already fully decoupled from any notion of "editing vs creating." They receive their state (list items, current cursor, selection) from `EditWidget::for_field()`, which reads from the live `TimeEntry` and `self.all_*` metadata lists. No changes to these widgets are needed.

The `edit_state_for_field()` helper already encapsulates widget construction:

```rust
pub(crate) struct EditState {
    pub(crate) date: NaiveDate,
    pub(crate) entry_index: usize,
    pub(crate) field: EditField,
    pub(crate) widget: EditWidget,
}
```

After adding `creating: bool`, the factory pattern is preserved cleanly by using struct update syntax at the two call sites that create `EditState` in creation mode:

```rust
// In add_entry_and_start_edit:
let (base_state, warn) = self.edit_state_for_field(date, entry_index, EditField::Start, entry);
self.edit = Some(EditState { creating: true, ..base_state });

// In commit_edit_field, when propagating to next field during creation:
let (next_state, warn) = self.edit_state_for_field(edit.date, edit.entry_index, next_field, entry);
self.edit = Some(EditState { creating: edit.creating, ..next_state });
```

`edit_state_for_field` itself returns `creating: false` by default (normal edit mode). No callsite in the existing edit path changes.

---

## 5. Precise Function Signatures and Logic

### 5.1 Modified `EditState`

```rust
pub(crate) struct EditState {
    pub(crate) date: NaiveDate,
    pub(crate) entry_index: usize,
    pub(crate) field: EditField,
    pub(crate) widget: EditWidget,
    pub(crate) creating: bool,  // true = draft, not yet committed to dirty model
}
```

### 5.2 New `add_entry_and_start_edit`

```rust
pub(crate) fn add_entry_and_start_edit(&mut self, date: NaiveDate) {
    let entries = self.file.days.entry(date).or_default();
    entries.push(TimeEntry {
        project: String::new(),
        account: String::new(),
        start: "09:00".to_string(),
        end_time: "17:00".to_string(),
        break_mins: 0,
        billable: true,
        description: String::new(),
        tags: Vec::new(),
    });
    // Intentionally do NOT set dirty=true here — entry is a draft.
    self.refresh_metadata();
    self.recompute();

    let entry_index = self.file.days[&date].len() - 1;
    self.select_collapsed_entry(date, entry_index);

    let Some(entry) = self.file.days.get(&date).and_then(|v| v.get(entry_index)) else {
        return;
    };
    let (base_state, warn) = self.edit_state_for_field(date, entry_index, EditField::Start, entry);
    if let Some(msg) = warn {
        self.push_app_message(AppMessageKind::Warning, msg);
    }
    self.edit = Some(EditState { creating: true, ..base_state });
}
```

### 5.3 Updated `cancel_edit`

```rust
pub(crate) fn cancel_edit(&mut self) {
    if let Some(edit) = self.edit.take() {
        if edit.creating {
            if let Some(entries) = self.file.days.get_mut(&edit.date) {
                if edit.entry_index < entries.len() {
                    entries.remove(edit.entry_index);
                }
                if entries.is_empty() {
                    self.file.days.remove(&edit.date);
                    self.expanded_days.remove(&edit.date);
                }
            }
            self.refresh_metadata();
            self.recompute();
            // dirty is NOT touched — it was never set during draft phase.
        }
    }
    self.maybe_retry_auto_reload();
}
```

### 5.4 Updated `commit_edit_field` — diff of logic changes

The three additions, in order within the existing `Some(Ok(()))` arm:

```rust
Some(Ok(())) => {
    // 1. Only mark dirty for committed (non-draft) edits.
    if !edit.creating {
        self.dirty = true;
        self.quit_pending = false;
    }
    self.refresh_metadata();
    self.recompute();

    // 2. Finalise creation when Tab is pressed from the last field.
    let finalising = edit.creating
        && matches!(edit.field, EditField::Tags)
        && matches!(dir, FieldNavDirection::Next);

    if finalising {
        self.dirty = true;
        self.quit_pending = false;
        // edit is already None (taken above); entry stays in model.
    } else {
        let next_field = match dir {
            FieldNavDirection::Next => Some(edit.field.next()),
            FieldNavDirection::Prev => Some(edit.field.prev()),
            FieldNavDirection::Stay => None,
        };
        if let Some(field) = next_field
            && let Some(entry) = self.file.days
                .get(&edit.date)
                .and_then(|e| e.get(edit.entry_index))
        {
            let (next_state, warn) =
                self.edit_state_for_field(edit.date, edit.entry_index, field, entry);
            if let Some(msg) = warn {
                self.push_app_message(AppMessageKind::Warning, msg);
            }
            // 3. Propagate the creating flag through all field transitions.
            self.edit = Some(EditState { creating: edit.creating, ..next_state });
        }
    }
}
```

---

## 6. Edge Cases and Safety Considerations

| Scenario | Behaviour |
|---|---|
| User opens external editor (`E`) during creation | `editor.rs` opens editor with current file on disk; creation mode has never set `dirty=true`, so the "unsaved changes" guard in `input.rs` **already blocks this**. No change needed. |
| File watcher fires a reload during creation | `reload()` already calls `self.edit = None` (line 1422). This silently discards the draft. This is acceptable (concurrent reload implies external change; draft should not persist). Consider adding a warning message: `"External reload — creation discarded"`. |
| Validation errors during draft commits | `apply_result` returns `Some(Err(err))` → the entry stays in `edit` with `creating=true`, error is pushed to message log. Identical to current edit-mode error handling. No change needed. |
| `delete_selected_entry` while creating | This path is only reachable with `app.edit.is_none()`, since `handle_edit_key` intercepts all keys when edit mode is active. No conflict possible. |
| `'s'` (save) while creating | `save` is also blocked while `app.edit.is_some()` because `input.rs` routes to `handle_edit_key`. The draft entry will never be saved mid-creation. |
| Creating on a date not yet in `file.days` | `add_entry_and_start_edit` uses `self.file.days.entry(date).or_default()`. On Esc, `cancel_edit` removes the empty vec, calls `self.file.days.remove(&edit.date)`, and clears `expanded_days` for that date. Handled explicitly in § 5.3. |

---

## 7. Step-by-Step Implementation Checklist

Tasks are ordered so that each step leaves the codebase in a compilable, passing state.

**Phase 1 — Data model (no behaviour change)**

- [ ] **1.** Add `creating: bool` to `EditState` in `state.rs`. Set it to `false` in the one existing callsite (`start_edit` → `edit_state_for_field`). `edit_state_for_field` should default `creating: false`. Compile. Verify existing edit flow works identically.

**Phase 2 — New creation entry point**

- [ ] **2.** Add `add_entry_and_start_edit()` to `impl App` in `state.rs`. Do not yet remove `add_entry`. Verify it compiles.
- [ ] **3.** In `input.rs`, change the `'n'` handler to call `add_entry_and_start_edit`. Remove the call to `add_entry`. Compile and smoke-test: pressing `'n'` should now open the Start time widget immediately.

**Phase 3 — Cancel / discard semantics**

- [ ] **4.** Update `cancel_edit()` in `state.rs` to check `edit.creating` and surgically remove the draft entry. Test: create an entry, press `Esc`, verify the entry is gone and the model is unmodified (dirty=false).

**Phase 4 — Commit / finalise semantics**

- [ ] **5.** Update `commit_edit_field()` in `state.rs` with the three changes from § 5.4: (a) skip `dirty=true` when `creating`, (b) propagate `creating` to next `EditState`, (c) finalise on `Tags + Next`. Test: Tab through all 8 fields; verify the entry appears in the table as dirty only after tabbing past Tags.
- [ ] **6.** Test `FieldNavDirection::Stay` (Enter key) during creation: field should commit its value, stay on the same field, `creating` stays true. Test `FieldNavDirection::Prev` (Shift+Tab): cycles backward through fields, `creating` stays true.

**Phase 5 — UX polish in draw layer**

- [ ] **7.** In `draw.rs`, pass `creating` from `app.edit` to the hint/title rendering. Update the `Esc` hint text. Update the Tags-field Tab hint when `creating`. Verify visually.

**Phase 6 — Cleanup and regression**

- [ ] **8.** Remove (or keep private, if needed for tests) the old `add_entry` method.
- [ ] **9.** Audit tests in `state.rs` (lines 1662–1736) — these test message wrapping, not editing, so they are unaffected. Add new unit tests for: `add_entry_and_start_edit` leaves `dirty=false`, `cancel_edit` with `creating=true` removes entry, full Tab-through finalises entry and sets `dirty=true`.
- [ ] **10.** Run the full build with `cargo clippy --all-targets -- -D warnings`. Fix any exhaustiveness warnings on `EditState` construction if Clippy emits them.

---

## 8. Files Changed: Summary

| File | Type of Change | Lines Affected |
|---|---|---|
| `src/tui/state.rs` | Extend `EditState`, new method, modify 2 methods | ~60 lines changed/added |
| `src/tui/input.rs` | 1-line swap in `'n'` handler | 1 line |
| `src/tui/draw.rs` | Cosmetic hint text in overlay | ~5–10 lines |
| All other files | **None** | — |

The existing `EditWidget::ListSelect`, `EditWidget::TagSelect`, `EditField::apply`, `build_list_items`, `handle_edit_key`, `draw_edit_overlay`, and all key-handling logic are **consumed unchanged**. The DRY and KISS goals are met by the design: creation mode is edit mode with one extra flag and three additional branch points.
