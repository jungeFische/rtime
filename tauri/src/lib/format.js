// Display helpers. Dates travel as ISO strings ("2026-09-30") and are read in
// UTC so local time zones never shift a day. Filter labels come from the core.

/** Same format as rtime's `format_hm`: "7h 05min". */
export function formatHm(minutes) {
  const h = Math.trunc(minutes / 60);
  const m = Math.abs(minutes % 60);
  return `${h}h ${String(m).padStart(2, '0')}min`;
}

const parse = (iso) => new Date(`${iso}T00:00:00Z`);

export function dayLabel(isoDate) {
  return parse(isoDate).toLocaleDateString('en-GB', {
    weekday: 'short', day: '2-digit', month: '2-digit', year: 'numeric', timeZone: 'UTC',
  });
}

/** An empty account, project or tag list entry: "(no account)" etc. */
export const NO_VALUE = '';
