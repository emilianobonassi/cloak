import type { Phase3RuntimeStatusDto, StopPart } from "../types/cloak";
import { errText } from "./format";
import { cloakIpc } from "./ipc";

export async function runPhase3DaemonOp(part: StopPart, action: "start" | "stop"): Promise<{ status: Phase3RuntimeStatusDto | null; message: string; failed: boolean }> {
  const label = part === "tor" ? "Tor" : "Sealed VM";
  try {
    const status = part === "tor"
      ? await (action === "stop" ? cloakIpc.stopTorDaemon() : cloakIpc.startTorDaemon())
      : await (action === "stop" ? cloakIpc.stopZkapiVm() : cloakIpc.startZkapiVm());
    const message = action === "stop" ? `${label} stopped` : ((part === "tor" ? status.torSummary : status.vmSummary) || `${label} started`);
    return { status, message, failed: false };
  } catch (err) {
    const refreshed = await cloakIpc.getPhase3RuntimeStatus().catch(() => null);
    const stop = refreshed ? (part === "tor" ? refreshed.torStop : refreshed.vmStop) : null;
    return { status: refreshed, message: stop ? stop.title : errText(err), failed: true };
  }
}
