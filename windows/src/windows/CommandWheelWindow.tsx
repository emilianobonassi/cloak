import { useEffect, useRef, useState } from "react";
import {
  Activity, AudioLines, BadgeCheck, BookOpen, Brain, Briefcase, Cable, Cloud, Cpu, Eraser, EyeOff,
  Globe, KeyRound, Laptop, Layers, LayoutGrid, Leaf, LineChart, Link2, Lock, MessageSquare, Mountain,
  Network, PauseCircle, PlayCircle, Server, Settings, ShieldCheck, Smartphone, Users, Zap, type LucideIcon,
} from "lucide-react";
import { RegentsCrown } from "../components/BrandMark";
import {
  COMMAND_WHEEL_GEOMETRY, COMMAND_WHEEL_SECTORS, SECTOR_META, activeSectorFromHit, annularWedgePath,
  buildCommandWheelSnapshot, dispatchCommandWheelAction, findCommandWheelItem, getCommandWheelItem,
  hitTestCommandWheel, hitsEqual, polarPoint, ring1RangeDegrees, ring2SliceAngles, stepSector,
  type CommandWheelActionId, type CommandWheelHit, type CommandWheelItem, type CommandWheelSector,
  type CommandWheelSnapshot, type CommandWheelTint,
} from "../lib/commandWheel";
import { useGuardedAsync, useTauriEvent, useWindowKeydown, useWindowReady } from "../lib/hooks";
import { cloakIpc, isTauriRuntime } from "../lib/ipc";
import { onActivateKey } from "../lib/uiHelpers";
import type { AppStateSnapshot } from "../types/cloak";

const SECTOR_ICONS: Record<Exclude<CommandWheelSector, "regents">, LucideIcon> = {
  ask: MessageSquare, local: Laptop, cloud: Cloud, private: Lock, work: Briefcase,
};
const MNEMONIC_TO_SECTOR: Record<string, CommandWheelSector> = {
  a: "ask", l: "local", c: "cloud", p: "private", w: "work", r: "regents",
};
const ACTION_ICONS: Record<string, LucideIcon> = {
  quickBar: Zap, newLocalChat: Laptop, newCloudChat: Cloud, settings: Settings,
  localModels: Cpu, localLibrary: BookOpen, localVoiceNotes: AudioLines, localMemory: Brain, localSecrets: KeyRound,
  cloudProviders: Cloud, connectedApps: Cable, liveActivity: Activity, trustProofs: BadgeCheck,
  privateWallet: Lock, profileLocalOnly: Laptop, profileAnonOnly: EyeOff, profileAllModes: Globe, scrubClipboard: Eraser,
  workOverview: LayoutGrid, "workApp:taskmarket": Briefcase, "workApp:yukon": Mountain, "workApp:arkhai": Server,
  "workApp:darkbloom": Zap, "workApp:antseed": Leaf, regentsHome: LayoutGrid, "regentsApp:keyfleet": Users,
  "regentsApp:patchbay": MessageSquare, "regentsApp:siwa": KeyRound, "regentsApp:autolaunch": LineChart,
  "regentsApp:techtree": Network, "regentsApp:chainagent": Link2, "regentsApp:defend": ShieldCheck,
  "regentsApp:protocol": Layers, "regentsApp:mobile": Smartphone,
};
const TINT_VAR: Record<CommandWheelTint, string> = {
  none: "transparent", accent: "var(--accent, #2563eb)", green: "var(--status-green)",
  amber: "var(--status-amber, #d97706)", purple: "#8b5cf6",
};
const actionIcon = (item: CommandWheelItem): LucideIcon =>
  item.id === "togglePauseApps" ? (item.isActive ? PlayCircle : PauseCircle) : (ACTION_ICONS[item.id] ?? LayoutGrid);

const DEFAULT_SNAPSHOT = buildCommandWheelSnapshot({
  profile: "privateCloud", localReady: true, connectedAppsCount: 0, appsPaused: false,
});
const {
  panelDiameter: PANEL_DIAMETER, hubRadius: HUB_RADIUS, ring1InnerRadius: R1_IN,
  ring1OuterRadius: R1_OUT, ring2InnerRadius: R2_IN, ring2OuterRadius: R2_OUT,
} = COMMAND_WHEEL_GEOMETRY;
const CENTER = PANEL_DIAMETER / 2;
const RING_SPEC = {
  1: {
    inner: R1_IN, outer: R1_OUT, mid: (R1_IN + R1_OUT) / 2, gap: 2.0, boxW: 68, boxH: 42,
    selPath: "cloak-wheel-path-ring1-active", selFg: "cloak-wheel-fg-strong",
    titleCls: "text-[10px] font-semibold tracking-[0.04em]",
  },
  2: {
    inner: R2_IN, outer: R2_OUT, mid: (R2_IN + R2_OUT) / 2, gap: 1.2, boxW: 74, boxH: 48,
    selPath: "cloak-wheel-path-selected", selFg: "cloak-wheel-fg-selected",
    titleCls: "max-w-[70px] text-[10.5px] font-semibold leading-[1.15]",
  },
} as const;
const WHEEL_IPC_ADAPTER = {
  openScreen: cloakIpc.openMainWindow, openQuickBar: cloakIpc.toggleQuickBar, openNewChat: cloakIpc.openNewChat,
  setProfile: cloakIpc.setSecurityProfile, scrubClipboard: cloakIpc.scrubClipboardSecrets,
  togglePauseApps: (doorPaused: boolean) => cloakIpc.updateSettings({ doorPaused }),
};

interface WheelSliceProps {
  ring: 1 | 2;
  angles: { start: number; end: number };
  title: string;
  ariaLabel?: string;
  selected: boolean;
  disabled?: boolean;
  activeDot?: boolean;
  badgeTint?: CommandWheelTint;
  badgeCount?: number;
  useCrown?: boolean;
  actionId?: string;
  sector?: CommandWheelSector;
  icon?: LucideIcon;
  onActivate: () => void;
}

function WheelSlice({
  ring, angles, title, ariaLabel = title, selected, disabled = false, activeDot = false,
  badgeTint = "none", badgeCount = 0, useCrown = false, actionId, sector, icon: Icon, onActivate,
}: WheelSliceProps) {
  const s = RING_SPEC[ring];
  const pos = polarPoint(s.mid, (angles.start + angles.end) / 2);
  const dotColor = selected && ring === 2 ? "var(--cta-text)" : badgeTint !== "none" ? TINT_VAR[badgeTint] : "var(--status-green)";
  const fgClass = selected ? s.selFg : disabled ? "cloak-wheel-fg-disabled" : "cloak-wheel-fg";
  return (
    <g
      role="menuitem" tabIndex={disabled ? -1 : 0} aria-label={ariaLabel}
      aria-expanded={ring === 1 ? selected : undefined} aria-disabled={ring === 2 ? disabled : undefined}
      data-wheel-action={actionId} data-wheel-sector={sector} data-selected={selected ? "true" : "false"}
      style={{ cursor: disabled ? "not-allowed" : "pointer" }} onKeyDown={disabled ? undefined : onActivateKey(onActivate)}
    >
      <path
        d={annularWedgePath(CENTER, CENTER, s.inner, s.outer, angles.start, angles.end, s.gap)}
        className={selected ? s.selPath : "cloak-wheel-path"}
      />
      <foreignObject
        x={CENTER + pos.x - s.boxW / 2} y={CENTER + pos.y - s.boxH / 2}
        width={s.boxW} height={s.boxH} className="pointer-events-none overflow-visible"
      >
        <div className={`flex h-full w-full flex-col items-center justify-center gap-1 text-center ${fgClass}`}>
          <span className="relative inline-flex items-center justify-center">
            {useCrown ? <RegentsCrown className="h-[11px] w-auto" />
              : Icon ? <Icon className="h-[15px] w-[15px]" strokeWidth={1.85} aria-hidden="true" /> : null}
            {badgeCount > 0 ? (
              <span
                className="absolute -top-1.5 -right-3 rounded-full px-1 text-[8px] font-bold leading-[12px] text-white"
                style={{ background: dotColor }}
              >{badgeCount > 9 ? "9+" : badgeCount}</span>
            ) : (activeDot || badgeTint !== "none") && (
              <span className="absolute -top-0.5 -right-2 h-1.5 w-1.5 rounded-full" style={{ background: dotColor }} />
            )}
          </span>
          <span className={s.titleCls}>{title}</span>
        </div>
      </foreignObject>
    </g>
  );
}

export function CommandWheelWindow({
  onCloseBrowserPreview, onBrowserAction,
}: {
  onCloseBrowserPreview?: () => void;
  onBrowserAction?: (actionId: CommandWheelActionId) => void | Promise<void>;
}) {
  const [snapshot, setSnapshot] = useState<CommandWheelSnapshot>(DEFAULT_SNAPSHOT);
  const [hit, setHit] = useState<CommandWheelHit>({ kind: "center" });
  const [lockedSector, setLockedSector] = useState<CommandWheelSector | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const refs = useRef({
    state: null as AppStateSnapshot | null, snapshot, hit, lockedSector, holdMode: false,
    openedAt: performance.now(), isOpen: false, hydrated: false, hydration: null as Promise<void> | null,
  });
  Object.assign(refs.current, { snapshot, hit, lockedSector });

  const refreshAct = useGuardedAsync(async (isCurrent) => {
    const [snap, connected, catalog, managed] = await Promise.all([
      cloakIpc.getAppState(), cloakIpc.listConnectedApps().catch(() => []),
      cloakIpc.listGgufCatalog().catch(() => null), cloakIpc.getManagedLlamaStatus().catch(() => null),
    ]);
    if (!isCurrent()) return;
    const balanceSummary = snap.trayCreditGlance && snap.securityProfile !== "localOnly" && !snap.offlineSessionEnforced
      ? snap.trayCreditGlance.headline : null;
    const nextSnap = buildCommandWheelSnapshot({
      profile: snap.securityProfile, offline: snap.offlineSessionEnforced, platform: snap.platform,
      localReady: Boolean(managed?.running || snap.localServerUrl || catalog?.models.some((m) => m.installed)),
      connectedAppsCount: connected.length, appsPaused: snap.doorPaused,
      balanceSummary, darkbloomAvailable: snap.platform === "macos",
    });
    Object.assign(refs.current, { state: snap, snapshot: nextSnap, hydrated: true });
    setSnapshot(nextSnap);
  });
  const refreshSnapshot = () => (refs.current.hydration = refreshAct.run().then(() => undefined));
  const sliceCountFor = (s: CommandWheelSector) => Math.max(1, refs.current.snapshot.items[s]?.length ?? 5);
  const lockSector = (sector: CommandWheelSector) => {
    setLockedSector(sector);
    setHit({ kind: "ring1", sector });
  };
  const resetWheel = (isOpen = false, holdMode = false) => {
    Object.assign(refs.current, isOpen ? { isOpen, holdMode, openedAt: performance.now() } : { isOpen, holdMode });
    setHit({ kind: "center" });
    setLockedSector(null);
  };
  const dismiss = () => {
    resetWheel();
    if (onCloseBrowserPreview) onCloseBrowserPreview();
    else if (isTauriRuntime()) void cloakIpc.hideUtilityWindow("commandwheel");
  };
  const executeAction = async (actionId: CommandWheelActionId) => {
    if (!refs.current.hydrated && !onBrowserAction) {
      await (refs.current.hydration ?? refreshSnapshot());
      if (!refs.current.hydrated) return;
    }
    if (!findCommandWheelItem(refs.current.snapshot, actionId)?.isEnabled) return;
    dismiss();
    if (onBrowserAction) return void (await onBrowserAction(actionId));
    try {
      await dispatchCommandWheelAction(actionId, {
        profile: refs.current.state?.securityProfile ?? "privateCloud",
        appsPaused: refs.current.state?.doorPaused ?? false,
        offline: refs.current.state?.offlineSessionEnforced ?? false,
      }, WHEEL_IPC_ADAPTER);
    } catch { /* ignore transient IPC errors during hide */ }
  };
  const runOrDismiss = (target: CommandWheelHit) => {
    const item = target.kind === "ring2" ? getCommandWheelItem(refs.current.snapshot, target.sector, target.sliceIndex) : null;
    if (item?.isEnabled) void executeAction(item.id);
    else dismiss();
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
    if (e.key === "Escape") {
      e.preventDefault();
      dismiss();
      return;
    }
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "Backspace") {
      if (refs.current.lockedSector) {
        e.preventDefault();
        setLockedSector(null);
        setHit({ kind: "center" });
      }
      return;
    }
    if (["Tab", "ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp"].includes(e.key)) {
      e.preventDefault();
      const delta = (e.key === "Tab" && e.shiftKey) || e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 1;
      lockSector(refs.current.lockedSector ? stepSector(refs.current.lockedSector, delta) : delta > 0 ? "ask" : "regents");
      return;
    }
    const mnemonic = MNEMONIC_TO_SECTOR[e.key.toLowerCase()];
    if (mnemonic) {
      e.preventDefault();
      lockSector(mnemonic);
      return;
    }
    const locked = refs.current.lockedSector;
    if (!locked && ["1", "2", "3", "4", "5", "6"].includes(e.key)) {
      e.preventDefault();
      lockSector(COMMAND_WHEEL_SECTORS[Number(e.key) - 1]);
      return;
    }
    const curHit = refs.current.hit;
    const isConfirm = e.key === "Enter" || e.key === " ";
    const item = locked && ["1", "2", "3", "4", "5"].includes(e.key)
      ? getCommandWheelItem(refs.current.snapshot, locked, Number(e.key) - 1)
      : isConfirm && curHit.kind === "ring2"
        ? getCommandWheelItem(refs.current.snapshot, curHit.sector, curHit.sliceIndex)
        : isConfirm && locked
          ? findCommandWheelItem(refs.current.snapshot, refs.current.snapshot.sectors[locked].primaryAction) : null;
    if (item?.isEnabled) {
      e.preventDefault();
      void executeAction(item.id);
    }
  });

  const pointerHit = (e: React.PointerEvent<SVGSVGElement>) => {
    const r = svgRef.current?.getBoundingClientRect();
    if (!r) return null;
    const dx = ((e.clientX - r.left) * PANEL_DIAMETER) / Math.max(r.width, 1) - CENTER;
    const dy = ((e.clientY - r.top) * PANEL_DIAMETER) / Math.max(r.height, 1) - CENTER;
    const dist = Math.hypot(dx, dy);
    return dist > R2_OUT + 10 ? null : { dist, hit: hitTestCommandWheel(dx, dy, refs.current.lockedSector, sliceCountFor) };
  };
  const handlePointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    const res = pointerHit(e);
    if (res && !hitsEqual(res.hit, refs.current.hit)) {
      setHit(res.hit);
      setLockedSector(activeSectorFromHit(res.hit));
    }
  };
  const handlePointerUp = (e: React.PointerEvent<SVGSVGElement>) => {
    if (performance.now() - refs.current.openedAt < 140) return;
    const res = pointerHit(e);
    if (!res || res.dist < HUB_RADIUS) return dismiss();
    if (res.hit.kind === "ring1") lockSector(res.hit.sector);
    else runOrDismiss(res.hit);
  };

  const activeSector = lockedSector ?? activeSectorFromHit(hit);
  const hovered = hit.kind === "ring2" ? getCommandWheelItem(snapshot, hit.sector, hit.sliceIndex) : null;
  const activeSectorState = activeSector ? snapshot.sectors[activeSector] : null;
  const hubTitle = hovered ? hovered.title : activeSector ? SECTOR_META[activeSector].title : snapshot.hubTitle;
  const hubSubtitle = hovered ? (hovered.disabledReason ?? hovered.detail ?? "")
    : activeSectorState ? activeSectorState.subtitle : snapshot.hubSubtitle;
  const dialRange = activeSector ? ring1RangeDegrees(activeSector) : null;

  return (
    <div role="dialog" aria-modal="true" aria-label="Cloak Command Wheel" className="cloak-wheel-root flex h-full w-full items-center justify-center">
      <svg
        ref={svgRef} viewBox={`0 0 ${PANEL_DIAMETER} ${PANEL_DIAMETER}`} width={PANEL_DIAMETER} height={PANEL_DIAMETER}
        className="cloak-wheel-svg block max-h-full max-w-full overflow-visible"
        onPointerMove={handlePointerMove} onPointerUp={handlePointerUp}
      >
        {activeSector && (
          <g key={activeSector} role="menu" className="cloak-wheel-ring2" aria-label={`${SECTOR_META[activeSector].title} actions`}>
            {ring2SliceAngles(activeSector, snapshot.items[activeSector].length).map((angles, idx) => {
              const item = snapshot.items[activeSector][idx];
              if (!item) return null;
              const selected = hit.kind === "ring2" && hit.sector === activeSector && hit.sliceIndex === idx && item.isEnabled;
              return (
                <WheelSlice
                  key={item.id} ring={2} angles={angles} title={item.title}
                  ariaLabel={item.disabledReason ? `${item.title} (${item.disabledReason})` : item.title}
                  selected={selected} disabled={!item.isEnabled} activeDot={item.isActive}
                  actionId={item.id} icon={actionIcon(item)} onActivate={() => void executeAction(item.id)}
                />
              );
            })}
          </g>
        )}
        <g role="menu" className="cloak-wheel-ring1" aria-label="Command Wheel sectors">
          {COMMAND_WHEEL_SECTORS.map((s) => {
            const st = snapshot.sectors[s];
            const meta = SECTOR_META[s];
            return (
              <WheelSlice
                key={s} ring={1} angles={ring1RangeDegrees(s)} title={meta.title}
                ariaLabel={`${meta.title} (${st.subtitle})`} selected={activeSector === s}
                disabled={st.isHiddenInSidebar} badgeTint={st.badgeTint} badgeCount={st.badgeCount}
                useCrown={meta.usesRegentsLogo} sector={s} icon={s === "regents" ? undefined : SECTOR_ICONS[s]}
                onActivate={() => lockSector(s)}
              />
            );
          })}
        </g>
        {dialRange && (
          <path
            d={annularWedgePath(CENTER, CENTER, HUB_RADIUS + 1.5, HUB_RADIUS + 4.5, dialRange.start, dialRange.end, 6)}
            className="cloak-wheel-dial-arc pointer-events-none"
          />
        )}
        <g
          role="button" tabIndex={0} data-wheel-hub="true" className="cursor-pointer"
          aria-label={hubSubtitle ? `Cancel Command Wheel (${hubTitle}, ${hubSubtitle})` : `Cancel Command Wheel (${hubTitle})`}
          onClick={dismiss} onKeyDown={onActivateKey(dismiss)}
        >
          <circle cx={CENTER} cy={CENTER} r={HUB_RADIUS} className="cloak-wheel-hub" />
          <foreignObject
            x={CENTER - HUB_RADIUS + 6} y={CENTER - HUB_RADIUS + 8}
            width={(HUB_RADIUS - 6) * 2} height={(HUB_RADIUS - 8) * 2} className="pointer-events-none overflow-visible"
          >
            <div className="flex h-full w-full flex-col items-center justify-center px-1 text-center select-text">
              {!activeSector && snapshot.hubTint !== "none" && (
                <span className="mb-0.5 h-1.5 w-1.5 rounded-full" style={{ background: TINT_VAR[snapshot.hubTint] }} />
              )}
              <span className="cloak-wheel-hub-title max-w-[104px] truncate text-[12px] font-semibold leading-tight">{hubTitle}</span>
              {hubSubtitle && (
                <span className="cloak-wheel-hub-sub mt-0.5 line-clamp-2 max-w-[104px] text-[9.5px] leading-[1.2]">{hubSubtitle}</span>
              )}
            </div>
          </foreignObject>
        </g>
      </svg>
    </div>
  );
}
export default CommandWheelWindow;
