<!-- User story: sprint-ready backlog item. Link to a parent epic when applicable.
     User Story: sprint-fähiges Backlog-Item. Bei Bedarf Epic verlinken. -->

## Parent epic / Übergeordnetes Epic

<!-- Link epic issue, e.g. #42 / Epic-Issue verlinken, z. B. #42 -->

## User story / User Story

- **As a / Als** …
- **I want / möchte ich** …
- **So that / damit** …

## Acceptance criteria / Akzeptanzkriterien

- [ ]
- [ ]
- [ ]

## Technical notes / Technische Hinweise

<!-- Optional: affected modules — tui/, model.rs, plain.rs, edit.rs, watcher.rs, .gitlab-ci.yml
     Optional: betroffene Module angeben -->

## Story points / Story Points

<!-- Adjust weight below / Gewicht unten anpassen -->

## Definition of done / Definition of Done

- [ ] `cargo test --locked` passes
- [ ] User-facing behavior documented in `docs/usage.md` (if applicable)
- [ ] Developer notes in `docs/architecture.md` (if applicable)
- [ ] Merge commit uses conventional prefix (`feat:`, `fix:`, …) per [docs/releasing.md](docs/releasing.md)

<!--
  Required GitLab labels (create in Settings → Labels if missing):
  Erforderliche GitLab-Labels (unter Einstellungen → Labels anlegen):
  user-story, area::tui, area::yaml, area::plain, area::install, area::docs, area::editor
-->

/label ~user-story
/weight 1
