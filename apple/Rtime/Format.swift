/// Same format as rtime's `format_hm`: `425` → `7h 05min`.
func formatHm(_ minutes: Int64) -> String {
    let sign = minutes < 0 ? "-" : ""
    let m = abs(minutes)
    return "\(sign)\(m / 60)h \(m % 60 < 10 ? "0" : "")\(m % 60)min"
}
