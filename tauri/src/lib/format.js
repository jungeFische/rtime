// Display helpers. Dates travel as ISO strings ("2026-09-30"); all date math
// runs in UTC so local time zones never shift a day.

/** Same format as rtime's `format_hm`: "7h 05min". */
export function formatHm(minutes) {
  const h = Math.trunc(minutes / 60);
  const m = Math.abs(minutes % 60);
  return `${h}h ${String(m).padStart(2, '0')}min`;
}

const parse = (iso) => new Date(`${iso}T00:00:00Z`);
const iso = (d) => d.toISOString().slice(0, 10);

export function addMonths(isoDate, delta) {
  const d = parse(isoDate);
  d.setUTCMonth(d.getUTCMonth() + delta, 1);
  return iso(d);
}

export function addDays(isoDate, delta) {
  const d = parse(isoDate);
  d.setUTCDate(d.getUTCDate() + delta);
  return iso(d);
}

export function monthLabel(isoDate) {
  return parse(isoDate).toLocaleDateString('en-GB', { month: 'short', year: 'numeric', timeZone: 'UTC' });
}

/** ISO 8601 week number, as the TUI's "KW n". */
export function isoWeek(isoDate) {
  const d = parse(isoDate);
  const day = (d.getUTCDay() + 6) % 7; // Monday = 0
  d.setUTCDate(d.getUTCDate() - day + 3); // Thursday decides the week's year
  const yearStart = new Date(Date.UTC(d.getUTCFullYear(), 0, 1));
  return Math.ceil(((d - yearStart) / 86400000 + 1) / 7);
}

export function weekLabel(isoDate) {
  const d = parse(isoDate);
  const dd = String(d.getUTCDate()).padStart(2, '0');
  const mm = String(d.getUTCMonth() + 1).padStart(2, '0');
  return `KW ${isoWeek(isoDate)} (${dd}.${mm}.)`;
}

export function dayLabel(isoDate) {
  return parse(isoDate).toLocaleDateString('en-GB', {
    weekday: 'short', day: '2-digit', month: '2-digit', year: 'numeric', timeZone: 'UTC',
  });
}

export const NO_VALUE = '';
export const NONE_LABEL = { accounts: '(no account)', projects: '(no project)', tags: '(no tags)' };
