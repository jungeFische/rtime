import SwiftUI

/// Date range, billable and the account/project/tag sections, as in the TUI's
/// sidebar. Every change goes to the core, which returns the new state.
struct FilterSidebar: View {
    let model: TimesheetModel
    let filters: FilterState

    var body: some View {
        List {
            Section {
                RadioRow(label: "All", selected: filters.date == .all) { model.setDateRange(.all) }
                RadioRow(label: filters.monthLabel, selected: filters.date == .month) {
                    model.setDateRange(.month)
                } accessory: {
                    Stepper(filters.date == .month) { model.stepPeriod(.month, $0) }
                }
                RadioRow(label: filters.weekLabel, selected: filters.date == .week) {
                    model.setDateRange(.week)
                } accessory: {
                    Stepper(filters.date == .week) { model.stepPeriod(.week, $0) }
                }
                RadioRow(label: "Today", selected: filters.date == .today) { model.setDateRange(.today) }
            } header: {
                SectionHeader(title: "Date range", restricting: filters.date != .all)
            }

            Section {
                RadioRow(label: "All", selected: filters.billable == .all) { model.setBillable(.all) }
                RadioRow(label: "Billable", selected: filters.billable == .billable) { model.setBillable(.billable) }
                RadioRow(label: "Non-billable", selected: filters.billable == .nonBillable) {
                    model.setBillable(.nonBillable)
                }
            } header: {
                SectionHeader(title: "Billable", restricting: filters.billable != .all)
            }

            // Like the radios above: "All" or one value. ⌘-click adds or removes
            // a value, so several can be shown together.
            ForEach(filters.sections, id: \.title) { section in
                Section {
                    RadioRow(label: "All", selected: !section.restricting) { model.showAll(section.facet) }
                    ForEach(section.values, id: \.name) { value in
                        RadioRow(
                            label: value.label,
                            selected: section.restricting && value.active,
                            muted: value.name.isEmpty
                        ) {
                            if NSEvent.modifierFlags.contains(.command) {
                                model.toggle(section.facet, value.name)
                            } else {
                                model.showOnly(section.facet, value.name)
                            }
                        }
                        .help("Click: only this · ⌘-click: add or remove")
                    }
                } header: {
                    let active = section.values.filter(\.active).count
                    SectionHeader(
                        title: section.title,
                        restricting: section.restricting,
                        count: section.restricting ? "\(active)/\(section.values.count)" : nil
                    )
                }
            }

            Button("Reset filters") { model.resetFilters() }
                .buttonStyle(.link)
                .padding(.top, 6)
        }
        .listStyle(.sidebar)
    }
}

/// Sections that narrow the view are tinted, like the magenta headings in the TUI.
private struct SectionHeader: View {
    let title: String
    let restricting: Bool
    var count: String? = nil

    var body: some View {
        HStack {
            Text(title)
            if let count {
                Text(count).monospacedDigit()
            }
        }
        .foregroundStyle(restricting ? AnyShapeStyle(.purple) : AnyShapeStyle(.secondary))
    }
}

private struct RadioRow<Accessory: View>: View {
    let label: String
    let selected: Bool
    var muted = false
    let action: () -> Void
    @ViewBuilder var accessory: () -> Accessory

    var body: some View {
        HStack {
            Button(action: action) {
                Label {
                    Text(label)
                        .italic(muted)
                        .foregroundStyle(muted ? .secondary : .primary)
                        .lineLimit(1)
                } icon: {
                    Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                        .foregroundStyle(selected ? Color.accentColor : .secondary)
                }
            }
            .buttonStyle(.plain)
            Spacer()
            accessory()
        }
    }
}

extension RadioRow where Accessory == EmptyView {
    init(label: String, selected: Bool, muted: Bool = false, action: @escaping () -> Void) {
        self.init(label: label, selected: selected, muted: muted, action: action) { EmptyView() }
    }
}

/// ‹ › to step the month or week; stepping also selects that range.
private struct Stepper: View {
    let active: Bool
    let step: (Int32) -> Void

    init(_ active: Bool, step: @escaping (Int32) -> Void) {
        self.active = active
        self.step = step
    }

    var body: some View {
        HStack(spacing: 2) {
            Button { step(-1) } label: { Image(systemName: "chevron.left") }
                .help("Previous")
            Button { step(1) } label: { Image(systemName: "chevron.right") }
                .help("Next")
        }
        .buttonStyle(.borderless)
        .foregroundStyle(active ? .primary : .secondary)
    }
}
