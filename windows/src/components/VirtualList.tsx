import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { computeVirtualWindow, type VirtualWindow } from "../lib/virtualWindow";

export { computeVirtualWindow, type VirtualWindow };

export function VirtualList<T>({
  items,
  itemKey,
  rowHeight = 76,
  maxHeight = 360,
  overscan = 6,
  filterPlaceholder,
  filterAriaLabel,
  matchesFilter,
  emptyText = "No items.",
  emptyMatchText = "No matching items.",
  renderItem,
}: {
  items: readonly T[];
  itemKey: (item: T, index: number) => string;
  rowHeight?: number;
  maxHeight?: number;
  overscan?: number;
  filterPlaceholder?: string;
  filterAriaLabel?: string;
  matchesFilter?: (item: T, normalizedQuery: string) => boolean;
  emptyText?: string;
  emptyMatchText?: string;
  renderItem: (item: T, index: number) => ReactNode;
}) {
  const [query, setQuery] = useState("");
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(maxHeight);
  const scrollerRef = useRef<HTMLDivElement | null>(null);

  const normalized = query.trim().toLowerCase();
  const filtered = useMemo(() => {
    if (!normalized || !matchesFilter) return items;
    return items.filter((item) => matchesFilter(item, normalized));
  }, [items, matchesFilter, normalized]);

  useEffect(() => {
    const el = scrollerRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const next = entries[0]?.contentRect.height;
      if (typeof next === "number" && next > 0) setViewportH(next);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const showFilter = Boolean(matchesFilter && (items.length > 5 || normalized.length > 0));
  const win = computeVirtualWindow(filtered.length, scrollTop, viewportH, rowHeight, overscan);
  const slice = filtered.slice(win.start, win.end);

  if (items.length === 0) {
    return <p className="text-[12px] text-sec">{emptyText}</p>;
  }

  return (
    <div className="space-y-2">
      {showFilter && (
        <div className="flex flex-wrap items-center gap-2">
          <input
            type="search"
            value={query}
            maxLength={256}
            onChange={(e) => {
              setQuery(e.target.value);
              setScrollTop(0);
              if (scrollerRef.current) scrollerRef.current.scrollTop = 0;
            }}
            placeholder={filterPlaceholder ?? "Filter items…"}
            aria-label={filterAriaLabel ?? filterPlaceholder ?? "Filter items"}
            className="cloak-input min-w-0 flex-1 basis-40 text-[12px]"
          />
          <span className="text-[11.5px] text-sec tabular-nums">
            {filtered.length.toLocaleString()} of {items.length.toLocaleString()}
          </span>
          {normalized.length > 0 && (
            <button
              type="button"
              className="cloak-btn-secondary px-2 py-0.5 text-[11px]"
              onClick={() => {
                setQuery("");
                setScrollTop(0);
              }}
            >
              Clear
            </button>
          )}
        </div>
      )}
      {filtered.length === 0 ? (
        <p className="text-[12px] text-sec">{emptyMatchText}</p>
      ) : (
        <div
          ref={scrollerRef}
          onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          style={{ maxHeight }}
          className="overflow-y-auto overscroll-contain rounded-[8px] border border-hairline bg-subtle/40 px-2.5 py-2"
        >
          {win.padTop > 0 && <div style={{ height: win.padTop }} aria-hidden="true" />}
          <div className="divide-y divide-hairline">
            {slice.map((item, offset) => {
              const idx = win.start + offset;
              return (
                <div key={itemKey(item, idx)} className="py-2 first:pt-0 last:pb-0">
                  {renderItem(item, idx)}
                </div>
              );
            })}
          </div>
          {win.padBottom > 0 && <div style={{ height: win.padBottom }} aria-hidden="true" />}
        </div>
      )}
    </div>
  );
}
