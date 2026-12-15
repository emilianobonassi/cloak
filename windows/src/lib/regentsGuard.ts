import type { SecurityProfile } from "../types/cloak";

export const LOCAL_REGENTS_SLUGS = new Set(["siwa", "defend", "mobile", "cloak", "gallery"]);

export function evaluateRegentsAccess(
  input: { securityProfile: SecurityProfile; offlineSessionEnforced?: boolean; tokenTor: boolean; torRunning: boolean },
  slug = "",
) {
  const online = input.securityProfile === "privateCloud" && !input.offlineSessionEnforced;
  const local = LOCAL_REGENTS_SLUGS.has(slug);
  const torNeeded = online && !local && input.tokenTor && !input.torRunning;
  const agentTorNeeded = online && input.tokenTor && !input.torRunning;
  return { online, local, torNeeded, canRunPublicLookup: online && !torNeeded, canRunAgentOnlineOp: online && !agentTorNeeded };
}

export function isRegentsAccountAllowed(profile: SecurityProfile, statusAllowed: boolean | undefined, offline = false) {
  return profile === "privateCloud" && !offline && (statusAllowed ?? true);
}
