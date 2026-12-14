import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { errText } from "./format";

export function humanizeSlug(raw: string | null | undefined, overrides?: Readonly<Record<string, string>>, fallback = "Unknown"): string {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed) return fallback;
  const direct = overrides?.[trimmed] ?? overrides?.[trimmed.toLowerCase()];
  if (direct) return direct;
  const spaced = trimmed.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/[_-]+/g, " ").replace(/\s+/g, " ").trim();
  return spaced ? spaced[0].toUpperCase() + spaced.slice(1) : fallback;
}

export async function settleAll<T extends readonly [string, Promise<unknown>][]>(entries: T) {
  const settled = await Promise.allSettled(entries.map(([, p]) => p)), errors: string[] = [];
  const values = settled.map((res, i) => (res.status === "fulfilled" ? res.value : (errors.push(`${entries[i][0]}: ${errText(res.reason)}`), null)));
  return { values: values as { [K in keyof T]: T[K] extends [string, Promise<infer V>] ? V | null : never }, errors };
}

export const fmtDiem = (value: number | null | undefined): string =>
  value == null || !Number.isFinite(value) ? "0.00 DIEM" : `${value.toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 4 })} DIEM`;
export const onActivateKey = (action: () => void) => (e: ReactKeyboardEvent) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); e.stopPropagation(); action(); } };
