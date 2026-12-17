export interface VirtualWindow {
  start: number;
  end: number;
  padTop: number;
  padBottom: number;
}

/** Computes a bounded virtualized slice window for large lists (O(1) mounted rows). */
export function computeVirtualWindow(
  total: number,
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  overscan = 6,
): VirtualWindow {
  if (total <= 0) {
    return { start: 0, end: 0, padTop: 0, padBottom: 0 };
  }
  const safeRow = Math.max(24, rowHeight);
  const safeView = Math.max(safeRow, viewportHeight);
  const safeScroll = Math.max(0, scrollTop);
  const firstVisible = Math.floor(safeScroll / safeRow);
  const visibleCount = Math.ceil(safeView / safeRow);
  const start = Math.max(0, firstVisible - overscan);
  const end = Math.min(total, firstVisible + visibleCount + overscan);
  return {
    start,
    end,
    padTop: start * safeRow,
    padBottom: Math.max(0, (total - end) * safeRow),
  };
}
