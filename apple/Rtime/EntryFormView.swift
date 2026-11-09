import SwiftUI

/// Create or edit one entry. Works on a copy; nothing is saved until Save,
/// and the core checks the times (an error keeps the dialog open).
struct EntryFormView: View {
    let form: TimesheetModel.EntryForm
    let names: KnownNames
    /// Description suggestions for (account, typed text).
    let suggest: (String, String) -> [DescriptionSuggestion]
    let onSave: (EntryDraft) -> Void
    let onDelete: (EntryKey) -> Void
    let onCancel: () -> Void

    @State private var draft: EntryDraft
    @State private var tagsText: String
    @State private var confirmingDelete = false
    @FocusState private var focused: Field?

    private enum Field { case start }

    init(
        form: TimesheetModel.EntryForm,
        names: KnownNames,
        suggest: @escaping (String, String) -> [DescriptionSuggestion],
        onSave: @escaping (EntryDraft) -> Void,
        onDelete: @escaping (EntryKey) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.form = form
        self.names = names
        self.suggest = suggest
        self.onSave = onSave
        self.onDelete = onDelete
        self.onCancel = onCancel
        _draft = State(initialValue: form.draft)
        _tagsText = State(initialValue: form.draft.tags.joined(separator: ", "))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(form.startsLive ? "New live entry" : form.key == nil ? "New entry" : "Edit entry")
                .font(.headline)
                .padding([.horizontal, .top], 20)

            if let error = form.error {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                    .padding(.horizontal, 20)
                    .padding(.top, 8)
            }

            Form {
                DatePicker("Date", selection: dateBinding, displayedComponents: .date)
                LabeledContent("Time") {
                    HStack {
                        TextField("Start", text: $draft.start, prompt: Text("HH:MM"))
                            .focused($focused, equals: .start)
                            .frame(width: 70)
                        Text("–")
                        TextField("End", text: $draft.end, prompt: Text("open"))
                            .frame(width: 70)
                            .help("Leave empty for an open entry")
                        Spacer()
                    }
                    .labelsHidden()
                    .monospacedDigit()
                }
                LabeledContent("Break") {
                    HStack {
                        TextField("Break", value: $draft.breakMinutes, format: .number)
                            .frame(width: 50)
                            .labelsHidden()
                        Stepper("", value: $draft.breakMinutes, in: 0...600, step: 5)
                            .labelsHidden()
                        Text("min").foregroundStyle(.secondary)
                    }
                }
                Toggle("Billable", isOn: $draft.billable)

                NameField(title: "Project", text: $draft.project, known: names.projects)
                NameField(title: "Account", text: $draft.account, known: names.accounts)
                DescriptionField(text: $draft.description, suggestions: suggest(draft.account, draft.description))
                TagsField(text: $tagsText, known: names.tags)
            }
            .formStyle(.grouped)

            HStack {
                if let key = form.key {
                    Button("Delete…", role: .destructive) { confirmingDelete = true }
                        .confirmationDialog("Delete this entry?", isPresented: $confirmingDelete) {
                            Button("Delete", role: .destructive) { onDelete(key) }
                        } message: {
                            Text("It is removed from the file right away.")
                        }
                }
                Spacer()
                Button("Cancel", role: .cancel, action: onCancel)
                    .keyboardShortcut(.cancelAction)
                Button("Save", action: save)
                    .keyboardShortcut(.defaultAction)
            }
            .padding(20)
        }
        .frame(width: 460)
        .onAppear { focused = .start }
    }

    private func save() {
        var result = draft
        result.tags = tagsText
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        onSave(result)
    }

    /// The draft keeps an ISO string; the picker wants a `Date`.
    private var dateBinding: Binding<Date> {
        Binding {
            ISODay.date(from: draft.date) ?? .now
        } set: {
            draft.date = ISODay.string(from: $0)
        }
    }
}

/// Free text with the names already used in the file as suggestions.
private struct NameField: View {
    let title: String
    @Binding var text: String
    let known: [String]

    var body: some View {
        TextField(title, text: $text)
            .textInputSuggestions {
                ForEach(matches, id: \.self) { Text($0).textInputCompletion($0) }
            }
    }

    private var matches: [String] {
        let query = text.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return known }
        return known.filter { $0.localizedCaseInsensitiveContains(query) && $0 != query }
    }
}

/// Free text with the TUI's suggestions: favorites (★) and recent
/// descriptions of the entry's account; typing searches every account.
private struct DescriptionField: View {
    @Binding var text: String
    let suggestions: [DescriptionSuggestion]

    var body: some View {
        TextField("Description", text: $text)
            .textInputSuggestions {
                ForEach(suggestions.filter { $0.text != text }, id: \.text) { suggestion in
                    HStack {
                        if suggestion.favorite {
                            Image(systemName: "star.fill").foregroundStyle(.yellow)
                        }
                        Text(suggestion.text)
                        if let other = suggestion.otherAccount {
                            Text(other).foregroundStyle(.secondary).font(.caption)
                        }
                    }
                    .textInputCompletion(suggestion.text)
                }
            }
    }
}

/// Comma-separated tags; known tags can be clicked to add or remove them.
private struct TagsField: View {
    @Binding var text: String
    let known: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            TextField("Tags", text: $text, prompt: Text("comma separated, e.g. dev, meeting"))
            if !known.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 4) {
                        ForEach(known, id: \.self) { tag in
                            let on = current.contains(tag)
                            Button(tag) { toggle(tag) }
                                .buttonStyle(.plain)
                                .font(.caption)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(on ? AnyShapeStyle(Color.accentColor.opacity(0.25)) : AnyShapeStyle(.quaternary), in: Capsule())
                        }
                    }
                }
            }
        }
    }

    private var current: [String] {
        text.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    private func toggle(_ tag: String) {
        var tags = current
        if let i = tags.firstIndex(of: tag) { tags.remove(at: i) } else { tags.append(tag) }
        text = tags.joined(separator: ", ")
    }
}

/// `yyyy-MM-dd` in the local calendar, as the core's dates.
@MainActor
enum ISODay {
    private static let formatter: DateFormatter = {
        let f = DateFormatter()
        f.calendar = Calendar(identifier: .gregorian)
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = .current
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    static func date(from iso: String) -> Date? { formatter.date(from: iso) }
    static func string(from date: Date) -> String { formatter.string(from: date) }
}
