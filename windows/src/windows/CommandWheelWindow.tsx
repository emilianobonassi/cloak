import { useEffect, useRef, useState } from "react";
import { Activity, AudioLines, BadgeCheck, BookOpen, Cable, Cloud, CreditCard, Eraser, EyeOff, FlaskConical, Globe, Laptop, LayoutGrid, Lock, MessageSquare, PauseCircle, PlayCircle, Settings, Shield, Zap, type LucideIcon } from "lucide-react";
import {
  COMMAND_WHEEL_GEOMETRY, COMMAND_WHEEL_QUADRANTS, QUADRANT_META, activeQuadrantFromHit, annularWedgePath, buildCommandWheelSnapshot, dispatchCommandWheelAction,
  findCommandWheelItem, getCommandWheelItem, hitTestCommandWheel, hitsEqual, polarPoint, ring1RangeDegrees, ring2SliceAngles,
  type CommandWheelActionId, type CommandWheelHit, type CommandWheelItem, type CommandWheelQuadrant, type CommandWheelSnapshot,
} from "../lib/commandWheel";
import { useGuardedAsync, useTauriEvent, useWindowKeydown, useWindowReady } from "../lib/hooks";
import { cloakIpc, isTauriRuntime } from "../lib/ipc";
import { onActivateKey } from "../lib/uiHelpers";
import type { AppStateSnapshot } from "../types/cloak";

const QUADRANT_ICONS: Record<CommandWheelQuadrant, LucideIcon> = { north: MessageSquare, east: Shield, south: Lock, west: LayoutGrid };
const DIR_KEYS: Record<string, CommandWheelQuadrant> = { ArrowUp: "north", w: "north", ArrowRight: "east", d: "east", ArrowDown: "south", s: "south", ArrowLeft: "west", a: "west" };
const ACTION_ICONS: Record<Exclude<CommandWheelActionId, "togglePauseApps">, LucideIcon> = {
  quickBar: Zap, newLocalChat: Laptop, newCloudChat: Cloud, voiceNote: AudioLines, profileLocalOnly: Laptop, profileAnonOnly: EyeOff, profileAllModes: Globe,
  scrubClipboard: Eraser, testSecretBlock: FlaskConical, liveActivity: Activity, trustProofs: BadgeCheck, connectedApps: Cable, cloudAndFunds: CreditCard, library: BookOpen, settings: Settings,
};
const actionIcon = (item: CommandWheelItem): LucideIcon => (item.id === "togglePauseApps" ? (item.isActive ? PlayCircle : PauseCircle) : ACTION_ICONS[item.id]);
const DEFAULT_SNAPSHOT = buildCommandWheelSnapshot({ profile: "privateCloud", localReady: true, connectedAppsCount: 0, appsPaused: false });
const { panelDiameter: PANEL_DIAMETER, hubRadius: HUB_RADIUS, ring1InnerRadius: R1_IN, ring1OuterRadius: R1_OUT, ring2InnerRadius: R2_IN, ring2OuterRadius: R2_OUT } = COMMAND_WHEEL_GEOMETRY;
const CENTER = PANEL_DIAMETER / 2;
const RING_SPEC = {
  1: { inner: R1_IN, outer: R1_OUT, mid: (R1_IN + R1_OUT) / 2, gap: 2.2, boxW: 76, boxH: 44, selPath: "cloak-wheel-path-ring1-active", selFg: "cloak-wheel-fg-strong", titleCls: "text-[10px] font-semibold tracking-[0.06em]" },
  2: { inner: R2_IN, outer: R2_OUT, mid: (R2_IN + R2_OUT) / 2, gap: 1.2, boxW: 72, boxH: 48, selPath: "cloak-wheel-path-selected", selFg: "cloak-wheel-fg-selected", titleCls: "max-w-[68px] text-[10.5px] font-semibold leading-[1.15]" },
} as const;
const WHEEL_IPC_ADAPTER = {
  openScreen: cloakIpc.openMainWindow, openQuickBar: cloakIpc.toggleQuickBar, openNewChat: cloakIpc.openNewChat, setProfile: cloakIpc.setSecurityProfile,
  togglePauseApps: (doorPaused: boolean) => cloakIpc.updateSettings({ doorPaused }), scrubClipboard: cloakIpc.scrubClipboardSecrets, testSecretBlock: () => cloakIpc.runSecretFirewallDemo().then(() => cloakIpc.openMainWindow("activity")),
};

function WheelSlice({ ring, angles, title, ariaLabel = title, selected, disabled = false, activeDot = false, actionId, quadrant, icon: Icon, onActivate }: {
  ring: 1 | 2; angles: { start: number; end: number }; title: string; ariaLabel?: string; selected: boolean; disabled?: boolean; activeDot?: boolean; actionId?: string; quadrant?: CommandWheelQuadrant; icon: LucideIcon; onActivate: () => void;
}) {
  const s = RING_SPEC[ring], pos = polarPoint(s.mid, (angles.start + angles.end) / 2);
  return (
    <g role="menuitem" tabIndex={disabled ? -1 : 0} aria-label={ariaLabel} aria-expanded={ring === 1 ? selected : undefined} aria-disabled={ring === 2 ? disabled : undefined} data-wheel-action={actionId} data-wheel-quadrant={quadrant} data-selected={selected ? "true" : "false"} style={{ cursor: disabled ? "not-allowed" : "pointer" }} onKeyDown={disabled ? undefined : onActivateKey(onActivate)}>
      <path d={annularWedgePath(CENTER, CENTER, s.inner, s.outer, angles.start, angles.end, s.gap)} className={selected ? s.selPath : "cloak-wheel-path"} />
      <foreignObject x={CENTER + pos.x - s.boxW / 2} y={CENTER + pos.y - s.boxH / 2} width={s.boxW} height={s.boxH} className="pointer-events-none overflow-visible">
        <div className={`flex h-full w-full flex-col items-center justify-center gap-1 text-center ${selected ? s.selFg : disabled ? "cloak-wheel-fg-disabled" : "cloak-wheel-fg"}`}>
          <span className="relative inline-flex items-center justify-center"><Icon className="h-[15px] w-[15px]" strokeWidth={1.85} aria-hidden="true" />{activeDot && <span className="absolute -top-0.5 -right-2 h-1.5 w-1.5 rounded-full" style={{ background: selected ? "var(--cta-text)" : "var(--status-green)" }} />}</span>
          <span className={s.titleCls}>{title}</span>
        </div>
      </foreignObject>
    </g>
  );
}

export function CommandWheelWindow({ onCloseBrowserPreview, onBrowserAction }: { onCloseBrowserPreview?: () => void; onBrowserAction?: (actionId: CommandWheelActionId) => void | Promise<void> }) {
  const [snapshot, setSnapshot] = useState<CommandWheelSnapshot>(DEFAULT_SNAPSHOT);
  const [hit, setHit] = useState<CommandWheelHit>({ kind: "center" }), [lockedQuadrant, setLockedQuadrant] = useState<CommandWheelQuadrant | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const refs = useRef({ state: null as AppStateSnapshot | null, snapshot, hit, lockedQuadrant, holdMode: false, openedAt: performance.now(), isOpen: false, hydrated: false, hydration: null as Promise<void> | null });
  Object.assign(refs.current, { snapshot, hit, lockedQuadrant });

  const refreshAct = useGuardedAsync(async (isCurrent) => {
    const [snap, connected, catalog, managed] = await Promise.all([cloakIpc.getAppState(), cloakIpc.listConnectedApps().catch(() => []), cloakIpc.listGgufCatalog().catch(() => null), cloakIpc.getManagedLlamaStatus().catch(() => null)]);
    if (!isCurrent()) return;
    const nextSnap = buildCommandWheelSnapshot({ profile: snap.securityProfile, localReady: Boolean(managed?.running || snap.localServerUrl || catalog?.models.some((m) => m.installed)), connectedAppsCount: connected.length, appsPaused: snap.doorPaused, balanceSummary: snap.trayCreditGlance && snap.securityProfile !== "localOnly" && !snap.offlineSessionEnforced ? snap.trayCreditGlance.headline : null, offline: snap.offlineSessionEnforced });
    Object.assign(refs.current, { state: snap, snapshot: nextSnap, hydrated: true });
    setSnapshot(nextSnap);
  });
  const refreshSnapshot = () => (refs.current.hydration = refreshAct.run().then(() => undefined));
  const lockQuadrant = (quadrant: CommandWheelQuadrant) => { setLockedQuadrant(quadrant); setHit({ kind: "ring1", quadrant }); };
  const resetWheel = (isOpen = false, holdMode = false) => {
    Object.assign(refs.current, isOpen ? { isOpen, holdMode, openedAt: performance.now() } : { isOpen, holdMode });
    setHit({ kind: "center" });
    setLockedQuadrant(null);
  };
  const dismiss = () => { resetWheel(); if (onCloseBrowserPreview) onCloseBrowserPreview(); else if (isTauriRuntime()) void cloakIpc.hideUtilityWindow("commandwheel"); };
  const executeAction = async (actionId: CommandWheelActionId) => {
    if (!refs.current.hydrated && !onBrowserAction) { await (refs.current.hydration ?? refreshSnapshot()); if (!refs.current.hydrated) return; }
    if (!findCommandWheelItem(refs.current.snapshot, actionId)?.isEnabled) return;
    dismiss();
    if (onBrowserAction) return void (await onBrowserAction(actionId));
    try { await dispatchCommandWheelAction(actionId, { profile: refs.current.state?.securityProfile ?? "privateCloud", appsPaused: refs.current.state?.doorPaused ?? false }, WHEEL_IPC_ADAPTER); }
    catch { /* ignore transient IPC errors during hide */ }
  };
  const runOrDismiss = (target: CommandWheelHit) => {
    const item = target.kind === "ring2" ? getCommandWheelItem(refs.current.snapshot, target.quadrant, target.sliceIndex) : null;
    if (item?.isEnabled) void executeAction(item.id); else dismiss();
  };

  const onListenerReady = useWindowReady("commandwheel", 3, cloakIpc.windowReady);
  useEffect(() => { void refreshSnapshot(); }, [refreshAct.run]);
  useTauriEvent(cloakIpc.onCommandWheelOpened, ({ holdMode }) => {
    if (refs.current.isOpen && refs.current.holdMode === holdMode && performance.now() - refs.current.openedAt < 500) return;
    resetWheel(true, holdMode);
    void refreshSnapshot();
  }, onListenerReady);
  useTauriEvent(cloakIpc.onCommandWheelReleased, () => {
    if (!refs.current.holdMode) return;
    refs.current.holdMode = false;
    if (refs.current.hit.kind === "center" && performance.now() - refs.current.openedAt < 220) return;
    runOrDismiss(refs.current.hit);
  }, onListenerReady);
  useTauriEvent(cloakIpc.onCommandWheelHidden, () => resetWheel(), onListenerReady);
  useWindowKeydown((e) => {
    if (e.key === "Escape") { e.preventDefault(); dismiss(); return; }
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const q = DIR_KEYS[e.key] ?? DIR_KEYS[e.key.toLowerCase()];
    if (q) { e.preventDefault(); lockQuadrant(q); return; }
    const item = ["1", "2", "3", "4"].includes(e.key) && refs.current.lockedQuadrant ? getCommandWheelItem(refs.current.snapshot, refs.current.lockedQuadrant, Number(e.key) - 1) : e.key === "Enter" && refs.current.hit.kind === "ring2" ? getCommandWheelItem(refs.current.snapshot, refs.current.hit.quadrant, refs.current.hit.sliceIndex) : null;
    if (item && (e.key !== "Enter" || item.isEnabled)) { e.preventDefault(); void executeAction(item.id); }
  });

  const pointerHit = (e: React.PointerEvent<SVGSVGElement>) => {
    const r = svgRef.current?.getBoundingClientRect();
    if (!r) return null;
    const dx = ((e.clientX - r.left) * PANEL_DIAMETER) / Math.max(r.width, 1) - CENTER, dy = ((e.clientY - r.top) * PANEL_DIAMETER) / Math.max(r.height, 1) - CENTER, dist = Math.hypot(dx, dy);
    return dist > R2_OUT + 8 ? null : { dist, hit: hitTestCommandWheel(dx, dy, refs.current.lockedQuadrant) };
  };
  const handlePointerMove = (e: React.PointerEvent<SVGSVGElement>) => { const res = pointerHit(e); if (res && !hitsEqual(res.hit, refs.current.hit)) { setHit(res.hit); setLockedQuadrant(activeQuadrantFromHit(res.hit)); } };
  const handlePointerUp = (e: React.PointerEvent<SVGSVGElement>) => {
    if (performance.now() - refs.current.openedAt < 140) return;
    const res = pointerHit(e);
    if (!res || res.dist < HUB_RADIUS) return dismiss();
    if (res.hit.kind === "ring1") lockQuadrant(res.hit.quadrant); else runOrDismiss(res.hit);
  };

  const activeQuadrant = lockedQuadrant ?? activeQuadrantFromHit(hit), hovered = hit.kind === "ring2" ? getCommandWheelItem(snapshot, hit.quadrant, hit.sliceIndex) : null;
  const hubTitle = hovered ? hovered.title : activeQuadrant ? QUADRANT_META[activeQuadrant].title : snapshot.hubTitle;
  const hubSubtitle = hovered ? (hovered.disabledReason ?? "") : activeQuadrant ? "" : snapshot.hubSubtitle;

  return (
    <div role="dialog" aria-modal="true" aria-label="Cloak Command Wheel" className="cloak-wheel-root flex h-full w-full items-center justify-center">
      <svg ref={svgRef} viewBox={`0 0 ${PANEL_DIAMETER} ${PANEL_DIAMETER}`} width={PANEL_DIAMETER} height={PANEL_DIAMETER} className="cloak-wheel-svg block max-h-full max-w-full overflow-visible" onPointerMove={handlePointerMove} onPointerUp={handlePointerUp}>
        {activeQuadrant && (
          <g key={activeQuadrant} role="menu" className="cloak-wheel-ring2" aria-label={`${QUADRANT_META[activeQuadrant].title} actions`}>
            {ring2SliceAngles(activeQuadrant).map((angles, idx) => {
              const item = snapshot.items[activeQuadrant][idx];
              return item && <WheelSlice key={item.id} ring={2} angles={angles} title={item.title} ariaLabel={item.disabledReason ? `${item.title} (${item.disabledReason})` : item.title} selected={hit.kind === "ring2" && hit.quadrant === activeQuadrant && hit.sliceIndex === idx && item.isEnabled} disabled={!item.isEnabled} activeDot={item.isActive} actionId={item.id} icon={actionIcon(item)} onActivate={() => void executeAction(item.id)} />;
            })}
          </g>
        )}
        <g role="menu" className="cloak-wheel-ring1" aria-label="Command Wheel quadrants">
          {COMMAND_WHEEL_QUADRANTS.map((q) => <WheelSlice key={q} ring={1} angles={ring1RangeDegrees(q)} title={QUADRANT_META[q].title} selected={activeQuadrant === q} quadrant={q} icon={QUADRANT_ICONS[q]} onActivate={() => lockQuadrant(q)} />)}
        </g>
        <g role="button" tabIndex={0} aria-label={hubSubtitle ? `Cancel Command Wheel (${hubTitle}, ${hubSubtitle})` : `Cancel Command Wheel (${hubTitle})`} data-wheel-hub="true" className="cursor-pointer" onClick={dismiss} onKeyDown={onActivateKey(dismiss)}>
          <circle cx={CENTER} cy={CENTER} r={HUB_RADIUS} className="cloak-wheel-hub" />
          <foreignObject x={CENTER - HUB_RADIUS + 5} y={CENTER - HUB_RADIUS + 8} width={(HUB_RADIUS - 5) * 2} height={(HUB_RADIUS - 8) * 2} className="pointer-events-none overflow-visible">
            <div className="flex h-full w-full flex-col items-center justify-center px-1 text-center select-text">
              <span className="max-w-full line-clamp-2 text-[11.5px] font-semibold leading-tight text-ink" title={hubTitle}>{hubTitle}</span>
              {hubSubtitle && <span className="mt-0.5 line-clamp-2 max-w-full text-[9.5px] font-medium leading-tight text-sec" title={hubSubtitle}>{hubSubtitle}</span>}
            </div>
          </foreignObject>
        </g>
      </svg>
    </div>
  );
}
