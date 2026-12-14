/// <reference types="vite/client" />
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

declare global { interface Window { __TAURI_INTERNALS__?: unknown; } }

export const isTauriRuntime = (): boolean => typeof window !== "undefined" && typeof window.__TAURI_INTERNALS__ !== "undefined";

export async function rpc<T>(cmd: string, args?: Record<string, unknown>, devFallback?: () => T | Promise<T>): Promise<T> {
  if (isTauriRuntime()) return args !== undefined ? invoke<T>(cmd, args) : invoke<T>(cmd);
  if (devFallback) return devFallback();
  if (import.meta.env.DEV) return (await import("../../tests/dev-fixtures/previewFixtures")).previewRpc<T>(cmd, args);
  throw new Error("This action is only available in the Regents Cloak desktop app.");
}

const DEV_BUS = import.meta.env.DEV ? new EventTarget() : null;
export function emitDevTauriEvent<T>(eventName: string, payload: T): void {
  if (import.meta.env.DEV && !isTauriRuntime() && DEV_BUS) {
    DEV_BUS.dispatchEvent(new CustomEvent(eventName, { detail: payload }));
  }
}

export const onEvent = async <T>(eventName: string, handler: (payload: T) => void): Promise<UnlistenFn> => {
  if (isTauriRuntime()) return listen<T>(eventName, (e) => handler(e.payload));
  if (import.meta.env.DEV) {
    const unsubPreview = (await import("../../tests/dev-fixtures/previewFixtures")).subscribePreviewEvent<T>(eventName, handler);
    if (!DEV_BUS) return unsubPreview;
    const fn = (ev: Event) => handler((ev as CustomEvent<T>).detail);
    DEV_BUS.addEventListener(eventName, fn);
    return () => {
      DEV_BUS.removeEventListener(eventName, fn);
      unsubPreview();
    };
  }
  return () => {};
};

export const onSignal = async (eventName: string, handler: () => void): Promise<UnlistenFn> => {
  if (isTauriRuntime()) return listen(eventName, () => handler());
  if (import.meta.env.DEV && DEV_BUS) {
    const fn = () => handler();
    DEV_BUS.addEventListener(eventName, fn);
    return () => DEV_BUS.removeEventListener(eventName, fn);
  }
  return () => {};
};

export const r0 = <R>() => 0 as unknown as R;
export const r1 = <A, R>(key?: string) => key as unknown as [A, R];
export const r2 = <A, B, R>(a: string, b: string) => [a, b] as unknown as [A, B, R];
export const bind0With = <M extends Record<string, unknown>>(
  spec: M,
  call: (key: string) => Promise<unknown>,
) => Object.fromEntries(Object.keys(spec).map((k) => [k, () => call(k)])) as {
  [K in keyof M]: () => Promise<M[K]>;
};
export const bind1With = <M extends Record<string, [unknown, unknown]>>(
  spec: M,
  call: (key: string, argName: string | undefined, v: unknown) => Promise<unknown>,
) => Object.fromEntries(
  Object.entries(spec).map(([k, a]) => [k, (v: unknown) => call(k, a as unknown as string | undefined, v)]),
) as { [K in keyof M]: (arg: M[K][0]) => Promise<M[K][1]> };
