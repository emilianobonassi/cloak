/** Pure, runtime-free state machine primitives shared by hooks, HUDs, and wallet views. */

export function createKeyedBusyTracker() {
  const counts = new Map<string, number>();
  const snapshot = (): ReadonlySet<string> => new Set(counts.keys());
  return {
    enter: (key: string) => { counts.set(key, (counts.get(key) ?? 0) + 1); return snapshot(); },
    leave: (key: string) => {
      const next = (counts.get(key) ?? 0) - 1;
      if (next <= 0) counts.delete(key);
      else counts.set(key, next);
      return snapshot();
    },
    isBusy: (key: string) => (counts.get(key) ?? 0) > 0,
    hasPrefix: (prefix: string) => [...counts.keys()].some((k) => k.startsWith(prefix)),
    latestKey: () => [...counts.keys()].at(-1) ?? null,
    size: () => counts.size,
    snapshot,
  };
}
export type KeyedBusyTracker = ReturnType<typeof createKeyedBusyTracker>;

export function createInFlightCounter() {
  let n = 0;
  return {
    enter: () => ++n > 0,
    leave: () => { n = Math.max(0, n - 1); return n > 0; },
    busy: () => n > 0,
    count: () => n,
  };
}
export type InFlightCounter = ReturnType<typeof createInFlightCounter>;

/** Deduplicates retried/duplicate HUD deliveries and prevents Prompt 1 completion from clearing Prompt 2. */
export function createHudPromptTracker(initialId: string | null = null, maxResolved = 64) {
  let active: string | null = initialId;
  const resolving = new Set<string>();
  const resolvedOrder: string[] = [];
  const resolved = new Set<string>();

  const remember = (id: string) => {
    if (!id || resolved.has(id)) return;
    resolved.add(id);
    resolvedOrder.push(id);
    while (resolvedOrder.length > maxResolved) {
      const oldest = resolvedOrder.shift();
      if (oldest !== undefined) resolved.delete(oldest);
    }
  };

  return {
    activeId: () => active,
    hasResolved: (id: string) => Boolean(id && resolved.has(id)),
    accept: (id: string) => {
      if (id && (active === id || resolving.has(id) || resolved.has(id))) return false;
      active = id || null;
      return true;
    },
    beginResolve: (id: string) => {
      if (!id || active !== id || resolving.has(id) || resolved.has(id)) return false;
      resolving.add(id);
      return true;
    },
    finishResolve: (id: string, ok: boolean) => {
      resolving.delete(id);
      if (!ok) return { shouldClearActive: false };
      remember(id);
      if (active !== id) return { shouldClearActive: false };
      active = null;
      return { shouldClearActive: true };
    },
  };
}
export type HudPromptTracker = ReturnType<typeof createHudPromptTracker>;

export function shouldAutoOpenShieldedWallet(
  status: { hasWallet: boolean; locked?: boolean; isOpen: boolean; sidecarVerified: boolean },
  forceOpen = false,
): boolean {
  return Boolean(status.hasWallet && !status.locked && (forceOpen || !status.isOpen) && status.sidecarVerified);
}

export function createRefreshLock() {
  let seq = 0, activeRefreshSeq: number | null = null;
  return {
    bump: () => ++seq,
    isCurrent: (token: number) => seq === token,
    beginRefresh: (force = false): number | null => {
      if (activeRefreshSeq !== null && !force) return null;
      activeRefreshSeq = ++seq;
      return activeRefreshSeq;
    },
    endRefresh: (token: number): boolean => {
      if (activeRefreshSeq !== token) return false;
      activeRefreshSeq = null;
      return true;
    },
    isRefreshing: () => activeRefreshSeq !== null,
  };
}
