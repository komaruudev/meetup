type SegmentTime = { readonly startMs: number; readonly endMs: number };

/**
 * Return the FIRST matching row, including when speakers overlap.
 * A project's timing snapshot is append-only while transcribing: word edits
 * and speaker corrections never mutate timestamps. Replacing the project or
 * filtering its rows creates a new lookup; no index outlives its source.
 */
export function createSegmentLookup(rows: readonly SegmentTime[]) {
  // Prefix maxima, not raw end times: nested intervals need not end in order.
  const ends: number[] = [];
  let previousStart = -Infinity;
  let ordered = true;

  return (time: number, grace = 0): number => {
    const count = rows.length;
    if (count < ends.length) {
      ends.length = 0;
      previousStart = -Infinity;
      ordered = true;
    }

    // Only the appended suffix is indexed, on the next actual query.
    for (let i = ends.length; ordered && i < count; i++) {
      const { startMs, endMs } = rows[i];
      if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs < previousStart) {
        ordered = false;
        break;
      }
      previousStart = startMs;
      ends.push(Math.max(ends[i - 1] ?? -Infinity, endMs));
    }

    if (!ordered) {
      // Preserve source-order precedence for nonchronological imported data.
      return rows.findIndex(({ startMs, endMs }) => time >= startMs && time <= endMs + grace);
    }
    let low = 0;
    let high = count;
    while (low < high) {
      const mid = low + Math.floor((high - low) / 2);
      if (ends[mid] + grace < time) low = mid + 1;
      else high = mid;
    }
    return low < count && time >= rows[low].startMs ? low : -1;
  };
}
