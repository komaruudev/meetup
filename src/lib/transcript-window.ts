export const ESTIMATED_TRANSCRIPT_ROW_HEIGHT = 114;
export const TRANSCRIPT_VIRTUALIZATION_THRESHOLD = 60;
const OVERSCAN_ROWS = 8;

export function getTranscriptWindow(count: number, scrollTop: number, viewportHeight: number) {
  const height = Number.isFinite(viewportHeight) ? Math.max(1, viewportHeight) : 1;
  const rawOffset = Number.isFinite(scrollTop) ? Math.max(0, scrollTop) : 0;
  const rowHeight = ESTIMATED_TRANSCRIPT_ROW_HEIGHT;
  const offset = Math.min(rawOffset, Math.max(0, count * rowHeight - height));

  if (count <= TRANSCRIPT_VIRTUALIZATION_THRESHOLD) {
    return { startIndex: 0, endIndex: count, topSpacerPx: 0, bottomSpacerPx: 0, offset };
  }

  const startIndex = Math.max(0, Math.floor(offset / rowHeight) - OVERSCAN_ROWS);
  const endIndex = Math.min(count, Math.ceil((offset + height) / rowHeight) + OVERSCAN_ROWS);
  return {
    startIndex,
    endIndex,
    topSpacerPx: startIndex * rowHeight,
    bottomSpacerPx: (count - endIndex) * rowHeight,
    offset,
  };
}
