<!-- Use this template to report incorrect behavior in rtime.
     Verwenden Sie diese Vorlage, um fehlerhaftes Verhalten in rtime zu melden. -->

## Summary / Zusammenfassung

<!-- Concise description of the bug / Kurze Beschreibung des Fehlers -->

## Environment / Umgebung

| Field / Feld | Value / Wert |
|--------------|--------------|
| rtime version (`rtime --version`) | |
| OS & architecture / OS & Architektur | <!-- e.g. darwin-aarch64, linux-x86_64 --> |
| Install method / Installationsmethode | <!-- install.sh, cargo install, local build --> |
| Terminal / Terminal | <!-- e.g. iTerm2, GNOME Terminal, VS Code integrated --> |

## Mode / Modus

<!-- Check the mode where the bug occurs / Haken setzen, wo der Fehler auftritt -->

- [ ] TUI (default)
- [ ] `--plain`
- [ ] `--watch`

## Steps to reproduce / Schritte zur Reproduktion

1.
2.
3.

## Expected behavior / Erwartetes Verhalten

<!-- What should happen? / Was sollte passieren? -->

## Actual behavior / Tatsächliches Verhalten

<!-- What happens instead? Include overlap/validation messages if relevant.
     Was passiert stattdessen? Bei Überlappungen Validierungsmeldungen angeben. -->

## Timesheet sample / Beispiel-Timesheet

<!-- Minimal YAML that reproduces the issue. See examples/timesheet.yaml for reference.
     Minimales YAML, das den Fehler reproduziert. Siehe examples/timesheet.yaml. -->

```yaml
# paste minimal repro here / minimales Repro hier einfügen
```

## Editor context (optional) / Editor-Kontext (optional)

<!-- Only if the bug involves external editing / Nur wenn externer Editor beteiligt ist -->

| Field / Feld | Value / Wert |
|--------------|--------------|
| `$EDITOR` / `RTIME_EDITOR` | |
| Editor / Editor | <!-- VS Code, Cursor, vim, … --> |

## Screenshots or terminal output / Screenshots oder Terminal-Ausgabe

<!-- Paste output in fenced code blocks / Ausgabe in Code-Blöcken einfügen -->

```
```

<!--
  Required GitLab labels (create in Settings → Labels if missing):
  Erforderliche GitLab-Labels (unter Einstellungen → Labels anlegen):
  bug, needs-triage, area::tui, area::yaml, area::plain, area::install, area::editor
-->

/label ~bug ~needs-triage
