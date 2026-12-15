import { useEffect, useEffectEvent, useRef, useState } from "react";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { cloakIpc, isTauriRuntime } from "../lib/ipc";
import { formatBytes } from "../lib/format";
import { useAppVersion, useAsyncAction } from "../lib/hooks";
import { updatesPausedTitle } from "../lib/navigation";
import { deviceNoun, updatesCheckingLabel, updatesHeading, type CloakPlatform } from "../lib/platform";
import { StatusNote, SubtlePanel, ToggleRow } from "./primitives";
import { OutsideLink } from "./Feedback";
import type { AppStateSnapshot, SecurityProfile } from "../types/cloak";

const releasesUrl = "https://github.com/regents-ai/cloak/releases";

type UpdateProps = {
  onStateUpdated: (next: AppStateSnapshot) => void;
  checkNow: boolean; onCheckStarted: () => void; onOpenSecuritySettings?: () => void; checksAutomatically: boolean; updateAvailable: string | null; securityProfile?: SecurityProfile; offlineSessionEnforced?: boolean; platform?: CloakPlatform;
};

export default function WindowsUpdates(props: UpdateProps) {
  const { platform = "windows", checkNow, onCheckStarted } = props;
  const version = useAppVersion("");
  const sectionRef = useRef<HTMLElement | null>(null);
  const showUpdates = useEffectEvent(() => {
    onCheckStarted();
    sectionRef.current?.focus({ preventScroll: true });
    sectionRef.current?.scrollIntoView({ block: "start" });
  });
  useEffect(() => { if (checkNow) showUpdates(); }, [checkNow]);

  return (
    <section ref={sectionRef} tabIndex={-1} aria-labelledby="windows-updates-heading" className="cloak-card scroll-mt-4 p-5 space-y-3">
      <h2 id="windows-updates-heading" className="text-[15px] font-semibold">{updatesHeading(platform)}</h2>
      {version && <p className="text-[13px] [overflow-wrap:anywhere]">Installed version {version}</p>}
      {platform === "linux" ? (
        <div dir="auto" className="space-y-2 text-[13px] text-sec [overflow-wrap:anywhere]">
          <p>Linux updates are manual. Download the latest Linux package for your processor from GitHub Releases, then quit Cloak.</p>
          <OutsideLink href={releasesUrl} label="Download on GitHub" />
          <p><strong>.deb or .rpm (x64 and ARM64)</strong> — Install the downloaded package with your package manager, then reopen Cloak.</p>
          <p><strong>AppImage (x64 only)</strong> — Save the new file separately. In your file manager, select only the new AppImage and open its properties. Under Permissions, allow it to run as a program.</p>
          <p>Replace the old copy only after the new AppImage opens. If the new file won’t open, reopen the old copy.</p>
        </div>
      ) : <AutomaticUpdates {...props} />}
    </section>
  );
}

function AutomaticUpdates({ checkNow, onStateUpdated, onOpenSecuritySettings, checksAutomatically, updateAvailable, securityProfile = "privateCloud", offlineSessionEnforced = false, platform = "windows" }: UpdateProps) {
  const [available, setAvailable] = useState(""), [status, setStatus] = useState("");
  const preference = useAsyncAction(async (on: boolean) => onStateUpdated(await cloakIpc.updateSettings({ checkUpdatesAutomatically: on })));
  const mounted = useRef(false), candidate = useRef<Update | null>(null);
  const clearnetAllowed = securityProfile === "privateCloud" && !offlineSessionEnforced, clearnetAllowedRef = useRef(clearnetAllowed);
  const pausedTitle = offlineSessionEnforced ? "Updates paused during Offline Session" : updatesPausedTitle(securityProfile);
  clearnetAllowedRef.current = clearnetAllowed;
  const blockedMessage = offlineSessionEnforced
    ? "Update checks use a direct internet connection and are paused while Offline Session is enabled. Turn off Offline Session to check for updates."
    : `Update checks use a direct internet connection and are paused while ${securityProfile === "localOnly" ? "Local PC only" : "Anonymous Cloud only"} is active. Switch Allowed connections to Cloud allowed to check for updates.`;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; void candidate.current?.close().catch(() => {}); candidate.current = null; };
  }, []);
  useEffect(() => {
    if (!clearnetAllowed) {
      void candidate.current?.close().catch(() => {});
      candidate.current = null;
      setAvailable("");
      setStatus("");
    }
  }, [clearnetAllowed]);

  const updateAct = useAsyncAction(async () => {
    const update = candidate.current;
    let helpersStopped = false;
    try {
      if (update) {
        let total = 0, got = 0;
        setStatus("Downloading and verifying the update…");
        await update.download((ev) => {
          if (!mounted.current || !clearnetAllowedRef.current) return;
          if (ev.event === "Started") total = ev.data.contentLength ?? 0;
          else if (ev.event === "Progress") {
            got += ev.data.chunkLength;
            setStatus(total > 0 ? `Downloading update… ${Math.min(100, Math.round((got / total) * 100))}% (${formatBytes(got)} / ${formatBytes(total)})` : `Downloading update… ${formatBytes(got)}`);
          } else if (ev.event === "Finished") setStatus("Verifying update signature…");
        });
        if (!mounted.current || !clearnetAllowedRef.current) { await update.close().catch(() => {}); candidate.current = null; if (mounted.current) setAvailable(""); return; }
        setStatus("Stopping local helpers and installing the update…");
        helpersStopped = true;
        await cloakIpc.prepareForUpdate();
        await update.install();
        candidate.current = null;
        if (mounted.current) { setAvailable(""); setStatus("Update installed. Restarting Cloak…"); }
      } else {
        setStatus(updatesCheckingLabel(platform));
        const next = await check({ timeout: 15000 });
        if (!mounted.current || !clearnetAllowedRef.current) { await next?.close(); return; }
        candidate.current = next; setAvailable(next?.version ?? "");
        setStatus(next ? `Version ${next.version} is available.` : "You’re up to date.");
      }
    } catch {
      if (!mounted.current || (!helpersStopped && !clearnetAllowedRef.current)) return;
      if (update) { await update.close().catch(() => {}); candidate.current = null; setAvailable(""); }
      setStatus(update ? (helpersStopped ? "Cloak couldn’t verify or install the update. Local helpers (Tor, VM, local models) were stopped — restart them or reopen Cloak." : "Cloak couldn’t download the update. Running services weren’t stopped; you can check again.") : "Cloak couldn’t check for updates. Check your connection and try again.");
    }
  });

  const checkOrInstall = () => {
    if (!clearnetAllowed) return setStatus(blockedMessage);
    if (!updateAct.inFlight()) void updateAct.run();
  };

  const startCheck = useEffectEvent(() => { if (clearnetAllowed && isTauriRuntime() && !candidate.current) checkOrInstall(); });
  useEffect(() => { if (checkNow || updateAvailable) startCheck(); }, [checkNow, updateAvailable]);

  return (
    <>
      {!clearnetAllowed && (
        <SubtlePanel className="space-y-1 text-[12px]">
          <p className="font-semibold text-ink">{pausedTitle}</p><p className="text-sec">{blockedMessage}</p>
          {onOpenSecuritySettings && <button type="button" onClick={onOpenSecuritySettings} className="text-[12px] font-medium text-info underline underline-offset-2 cursor-pointer hover:opacity-80">Settings</button>}
        </SubtlePanel>
      )}
      <ToggleRow title="Check automatically" checked={checksAutomatically} disabled={preference.busy || (!clearnetAllowed && !checksAutomatically)}
        description={clearnetAllowed ? `Once a day, straight from this ${deviceNoun(platform)}. Never shares chat data, and installs only when you choose.` : "This preference applies only when Cloud allowed is active."}
        onChange={(on) => void preference.run(on)} />
      {preference.busy && <p role="status" className="text-[12px] text-sec">Saving preference…</p>}
      <StatusNote error={preference.error} />
      <div className="flex flex-wrap items-center gap-2">
        <button type="button" className="cloak-btn-secondary" disabled={updateAct.busy || !clearnetAllowed || !isTauriRuntime()} onClick={checkOrInstall}>{available ? "Install and restart" : "Check for updates"}</button>
        <OutsideLink href={releasesUrl} label="Download on GitHub" />
      </div>
      <p role="status" aria-live="polite" className="min-h-[1lh] text-[13px]">{status}</p>
    </>
  );
}
