import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { getVersion } from "@tauri-apps/api/app";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { errText } from "./format";
import { isTauriRuntime, rpc } from "./rpc";
import { createInFlightCounter, createKeyedBusyTracker } from "./stateHelpers";
import type { ScrubPreviewResult } from "../types/cloak";

export function useAsyncAction<TArgs extends unknown[], TRes>(fn: (...args: TArgs) => Promise<TRes>, onError?: (msg: string) => void) {
  const [busy, setBusy] = useState(false), [error, setError] = useState<string | null>(null);
  const fnRef = useRef(fn), onErrorRef = useRef(onError), inFlightRef = useRef(createInFlightCounter()), mountedRef = useRef(true);
  fnRef.current = fn; onErrorRef.current = onError;
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; }; }, []);
  const run = useCallback(async (...args: TArgs): Promise<TRes | undefined> => {
    inFlightRef.current.enter();
    if (mountedRef.current) { setBusy(true); setError(null); }
    try { return await fnRef.current(...args); }
    catch (err) { const msg = errText(err); if (mountedRef.current) setError(msg); onErrorRef.current?.(msg); return undefined; }
    finally { const stillBusy = inFlightRef.current.leave(); if (mountedRef.current) setBusy(stillBusy); }
  }, []);
  return { busy, error, setError, clearError: useCallback(() => setError(null), []), inFlight: useCallback(() => inFlightRef.current.busy(), []), run };
}

export function useTauriEvent<TArgs extends unknown[]>(
  subscribe: (handler: (...args: TArgs) => void) => Promise<UnlistenFn>,
  handler: (...args: TArgs) => void,
  onSubscribed?: () => void,
) {
  const ref = useRef(handler), readyRef = useRef(onSubscribed);
  ref.current = handler; readyRef.current = onSubscribed;
  useEffect(() => {
    let active = true, stop: UnlistenFn | undefined;
    void subscribe((...args) => { if (active) ref.current(...args); }).then(
      (fn) => { if (active) { stop = fn; readyRef.current?.(); } else fn(); },
      () => { if (active) readyRef.current?.(); },
    );
    return () => { active = false; stop?.(); };
  }, [subscribe]);
}

/** Fires `signal(label)` once after all `expectedListeners` Tauri event subscriptions attach. */
export function useWindowReady(label: string | undefined, expectedListeners: number, signal: (lbl: string) => Promise<void>) {
  const remainingRef = useRef(expectedListeners), signaledRef = useRef(false), signalRef = useRef(signal);
  signalRef.current = signal;
  useEffect(() => {
    remainingRef.current = expectedListeners; signaledRef.current = false;
    if (label && expectedListeners <= 0) { signaledRef.current = true; void signalRef.current(label); }
  }, [label, expectedListeners]);
  return useCallback(() => {
    if (!label || signaledRef.current) return;
    remainingRef.current -= 1;
    if (remainingRef.current <= 0) { signaledRef.current = true; void signalRef.current(label); }
  }, [label]);
}

export function useQuoteCountdown(expiresAtUnix: number | null | undefined) {
  const [nowUnix, setNowUnix] = useState(() => Math.floor(Date.now() / 1000));
  useEffect(() => {
    if (!expiresAtUnix) return;
    setNowUnix(Math.floor(Date.now() / 1000));
    const timer = window.setInterval(() => setNowUnix(Math.floor(Date.now() / 1000)), 1000);
    return () => window.clearInterval(timer);
  }, [expiresAtUnix]);
  return { nowUnix, secondsLeft: expiresAtUnix ? Math.max(0, expiresAtUnix - nowUnix) : 0, expired: Boolean(expiresAtUnix && nowUnix >= expiresAtUnix) };
}

export function useCopyText(onAnnounce?: (msg: string) => void) {
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null), mountedRef = useRef(true), onAnnounceRef = useRef(onAnnounce);
  onAnnounceRef.current = onAnnounce;
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; if (timerRef.current !== null) { window.clearTimeout(timerRef.current); timerRef.current = null; } };
  }, []);
  const copy = useCallback(async (text: string, label?: string, key = label ?? "default") => {
    try {
      await navigator.clipboard.writeText(text);
      if (!mountedRef.current) return false;
      setCopiedKey(key);
      onAnnounceRef.current?.(label ? `Copied ${label}` : "Copied to clipboard");
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => { timerRef.current = null; if (mountedRef.current) setCopiedKey((cur) => (cur === key ? null : cur)); }, 1600);
      return true;
    } catch {
      onAnnounceRef.current?.(label ? `Couldn't copy ${label}. Select text to copy manually.` : "Select text to copy manually");
      return false;
    }
  }, []);
  return { copiedKey, copy };
}

export function useKeyedAsync(onError?: (msg: string) => void) {
  const [busyKeys, setBusyKeys] = useState<ReadonlySet<string>>(() => new Set()), [error, setError] = useState<string | null>(null);
  const trackerRef = useRef(createKeyedBusyTracker()), mountedRef = useRef(true), onErrorRef = useRef(onError);
  onErrorRef.current = onError;
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; }; }, []);
  const run = useCallback(async <T,>(key: string, fn: () => Promise<T>): Promise<T | undefined> => {
    const next = trackerRef.current.enter(key);
    if (mountedRef.current) { setBusyKeys(next); setError(null); }
    try { return await fn(); }
    catch (err) { const msg = errText(err); if (mountedRef.current) setError(msg); onErrorRef.current?.(msg); return undefined; }
    finally { const after = trackerRef.current.leave(key); if (mountedRef.current) setBusyKeys(after); }
  }, []);
  const isBusy = useCallback((key: string) => busyKeys.has(key), [busyKeys]);
  const hasBusyPrefix = useCallback((prefix: string) => { for (const k of busyKeys) if (k.startsWith(prefix)) return true; return false; }, [busyKeys]);
  const busyKey = busyKeys.size > 0 ? Array.from(busyKeys).at(-1)! : null;
  return { busyKey, busyKeys, isBusy, hasBusyPrefix, busy: busyKeys.size > 0, error, setError, clearError: useCallback(() => setError(null), []), run };
}

export function usePolling(enabled: boolean, intervalMs: number, fn: () => void | Promise<void>) {
  const ref = useRef(fn), inFlightRef = useRef(false);
  ref.current = fn;
  useEffect(() => {
    if (!enabled) return;
    const id = window.setInterval(() => {
      if (inFlightRef.current) return;
      inFlightRef.current = true;
      void Promise.resolve(ref.current()).finally(() => { inFlightRef.current = false; });
    }, intervalMs);
    return () => window.clearInterval(id);
  }, [enabled, intervalMs]);
}

export function useSeqGuard() {
  const seqRef = useRef(0);
  return useMemo(() => ({
    next: () => ++seqRef.current,
    isCurrent: (seq: number) => seqRef.current === seq,
    invalidate: () => { seqRef.current += 1; },
  }), []);
}

export function useDirtyDrafts<T extends Record<string, string>>(incoming: T) {
  const [drafts, setDrafts] = useState<T>(incoming);
  const dirtyRef = useRef(new Set<keyof T>());
  const syncSig = JSON.stringify(incoming);
  useEffect(() => {
    setDrafts((cur) => {
      const next = { ...cur }; let changed = false;
      for (const k of Object.keys(incoming) as Array<keyof T>) {
        if (!dirtyRef.current.has(k) && cur[k] !== incoming[k]) { next[k] = incoming[k]; changed = true; }
      }
      return changed ? next : cur;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [syncSig]);
  const setDraft = useCallback((patch: Partial<T>) => {
    (Object.keys(patch) as Array<keyof T>).forEach((k) => dirtyRef.current.add(k));
    setDrafts((cur) => ({ ...cur, ...patch }));
  }, []);
  const clearDirty = useCallback((...keys: Array<keyof T>) => { keys.forEach((k) => dirtyRef.current.delete(k)); }, []);
  return { drafts, setDraft, setDrafts, dirtyRef, clearDirty };
}

export function useDismissOnOutsideOrEscape(open: boolean, ref: RefObject<HTMLElement | null>, onClose: (via: "outside" | "escape") => void) {
  const onCloseRef = useRef(onClose); onCloseRef.current = onClose;
  useEffect(() => {
    if (!open) return;
    const ac = new AbortController();
    document.addEventListener("pointerdown", (e) => { if (ref.current && !ref.current.contains(e.target as Node)) onCloseRef.current("outside"); }, { signal: ac.signal });
    document.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.stopPropagation(); onCloseRef.current("escape"); } }, { signal: ac.signal });
    return () => ac.abort();
  }, [open, ref]);
}

/** Async action with sequence guard so stale in-flight completions never overwrite newer state. */
export function useGuardedAsync<TArgs extends unknown[], TRes>(fn: (isCurrent: () => boolean, ...args: TArgs) => Promise<TRes>, onError?: (msg: string) => void) {
  const [busy, setBusy] = useState(false), [error, setError] = useState<string | null>(null);
  const seq = useSeqGuard(), fnRef = useRef(fn), onErrorRef = useRef(onError), mountedRef = useRef(true);
  fnRef.current = fn; onErrorRef.current = onError;
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; seq.invalidate(); }; }, [seq]);
  const run = useCallback(async (...args: TArgs): Promise<TRes | undefined> => {
    const token = seq.next(), isCurrent = () => mountedRef.current && seq.isCurrent(token);
    if (mountedRef.current) { setBusy(true); setError(null); }
    try { return await fnRef.current(isCurrent, ...args); }
    catch (err) { const msg = errText(err); if (isCurrent()) setError(msg); onErrorRef.current?.(msg); return undefined; }
    finally { if (isCurrent()) setBusy(false); }
  }, [seq]);
  return { busy, error, setError, clearError: useCallback(() => setError(null), []), invalidate: seq.invalidate, run };
}

/** Async action paired with a transient success notice + optional global announcement. */
export function useNotifiedAction(onAnnounce?: (msg: string) => void) {
  const [notice, setNotice] = useState<string | null>(null), announceRef = useRef(onAnnounce);
  announceRef.current = onAnnounce;
  const act = useAsyncAction(async (fn: () => Promise<string | void>) => {
    setNotice(null);
    const msg = await fn();
    if (typeof msg === "string" && msg) { setNotice(msg); announceRef.current?.(msg); }
    return msg;
  });
  return { ...act, notice, setNotice, clearNotice: useCallback(() => setNotice(null), []) };
}

export function useAppVersion(fallback = ""): string {
  const [version, setVersion] = useState(fallback);
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    void getVersion().then((v) => { if (active) setVersion(v); }, () => {});
    return () => { active = false; };
  }, []);
  return version;
}

export function useLocalStorageState<T>(key: string, fallback: T, parse?: (raw: string) => T, serialize: (value: T) => string = String): [T, (next: T | ((prev: T) => T)) => void] {
  const [value, setValue] = useState<T>(() => {
    try { const raw = window.localStorage.getItem(key); return raw === null ? fallback : parse ? parse(raw) : (raw as unknown as T); }
    catch { return fallback; }
  });
  const serializeRef = useRef(serialize); serializeRef.current = serialize;
  const setPersisted = useCallback((next: T | ((prev: T) => T)) => {
    setValue((prev) => {
      const resolved = typeof next === "function" ? (next as (p: T) => T)(prev) : next;
      try { window.localStorage.setItem(key, serializeRef.current(resolved)); } catch { /* ignore */ }
      return resolved;
    });
  }, [key]);
  return [value, setPersisted];
}

export function useWindowKeydown(handler: (e: KeyboardEvent) => void, enabled = true) {
  const onKey = useEffectEvent(handler);
  useEffect(() => {
    if (!enabled) return;
    const listener = (e: KeyboardEvent) => onKey(e);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, [enabled]);
}

export function useWindowFocus(onFocus: () => void, onBlur?: () => void) {
  const onFocusEv = useEffectEvent(onFocus), onBlurEv = useEffectEvent(() => onBlur?.());
  useEffect(() => {
    let active = true, unlisten: (() => void) | undefined;
    if (isTauriRuntime()) {
      void import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) => getCurrentWindow().onFocusChanged(({ payload: focused }) => { if (active) (focused ? onFocusEv : onBlurEv)(); }))
        .then((stop) => { if (active) unlisten = stop; else stop(); }, () => {});
    } else onFocusEv();
    return () => { active = false; unlisten?.(); };
  }, []);
}

export function useScrubPreview(text: string, maskEntities: boolean, delayMs = 80): ScrubPreviewResult | null {
  const [preview, setPreview] = useState<ScrubPreviewResult | null>(null);
  useEffect(() => {
    if (!text) { setPreview(null); return; }
    let active = true;
    const timer = window.setTimeout(() => {
      void rpc<ScrubPreviewResult>("scrub_preview", { text, maskEntities }).then((res) => { if (active) setPreview(res); }, () => { if (active) setPreview(null); });
    }, delayMs);
    return () => { active = false; window.clearTimeout(timer); };
  }, [text, maskEntities, delayMs]);
  return preview;
}

export function useDedupedEvent<T>(windowMs = 600) {
  const lastRef = useRef<{ value: T; at: number } | null>(null);
  return useCallback((value: T): boolean => {
    const now = performance.now(), prev = lastRef.current;
    if (prev && prev.value === value && now - prev.at < windowMs) return false;
    lastRef.current = { value, at: now };
    return true;
  }, [windowMs]);
}

/** Tracks component mount lifetime, invalidates optional sequence guard on unmount, and guards announcements. */
export function useActiveScope(
  announce: (msg: string) => void,
  seqGuard?: ReturnType<typeof useSeqGuard>,
) {
  const active = useRef(false);
  const onAnnounce = useCallback((message: string) => {
    if (active.current) announce(message);
  }, [announce]);
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      seqGuard?.invalidate();
    };
  }, [seqGuard]);
  return { active, onAnnounce };
}

/** Schedules a one-shot timer firing slightly after `deadlineMs` within safe timer bounds. */
export function useDeadlineTimer(deadlineMs: number | null, onFire: () => void, capMs = 2_147_483_647) {
  const fire = useEffectEvent(onFire);
  useEffect(() => {
    if (deadlineMs === null) return;
    const delay = Math.min(capMs, Math.max(250, deadlineMs - Date.now() + 250));
    const timer = window.setTimeout(() => fire(), delay);
    return () => window.clearTimeout(timer);
  }, [deadlineMs, capMs]);
}
