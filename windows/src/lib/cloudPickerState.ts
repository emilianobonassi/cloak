import {
  DOOR_ROUTE_META, type AppStateSnapshot, type ChainBalanceSummaryDto,
  type OrbioSuiteStatusDto, type Phase3RuntimeStatusDto, type ProviderCredentialsStatusDto, type VeniceCreditBalanceDto,
} from "../types/cloak.ts";
import type { CloudRoute } from "./models";
import type { CloudProviderTab } from "./navigation.ts";

const USD_FMT = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" });

export interface OgStatusLite { authKind: "none" | "developerApiKey" | "chatSession" | "refreshUncertain"; walletAddress: string | null; paymentUncertainPending?: boolean; }
export interface OgOpgLite { opgBalanceDisplay: string; opgBalanceWei?: string; hasMinimumGas: boolean; }
export interface CloudProviderItemState { isReady: boolean; actionLabel: string; creditsText: string; detail: string; }
export interface CloudProviderMeta { route: CloudRoute; title: string; subtitle: (state: AppStateSnapshot) => string; tab: Exclude<CloudProviderTab, "wallets">; group: "private" | "other"; }

export const CLOUD_PROVIDERS: readonly CloudProviderMeta[] = [
  { route: "zkapi", title: "Anon Inference", subtitle: () => "Anonymous · ETH deposit", tab: "zkapi", group: "private" },
  { route: "near", title: "NEAR TEE", subtitle: () => "Encrypted cloud · NEAR key", tab: "near", group: "private" },
  { route: "phala", title: "Phala", subtitle: () => "Verified hardware · Phala key", tab: "phala", group: "private" },
  {
    route: "blackthorn",
    title: "Arcium Blackthorn",
    subtitle: () => "GPU-only CC + 3-party MPC · No CPU TEE",
    tab: "blackthorn",
    group: "private",
  },
  { route: "tempo", title: "Boundless", subtitle: () => "Tempo USDC.e · Local rewrite", tab: "boundless", group: "private" },
  { route: "venice", title: "Venice", subtitle: (s) => `No-logging · ${s.venicePays === "key" ? "DIEM / key" : "Base USDC"}`, tab: "venice", group: "private" },
  { route: "surplus", title: "Surplus", subtitle: () => "Discounted no-logging · Base USDC", tab: "surplus", group: "private" },
  { route: "chutes", title: "Chutes", subtitle: (s) => s.chutesE2eeEnabled ? "Encrypted mode blocked (501)" : "Standard HTTPS", tab: "chutes", group: "private" },
  { route: "orbio_incognito", title: "Orbio Incognito", subtitle: () => "Verified enclave · Orbio account", tab: "orbio", group: "private" },
  { route: "orbio_gateway", title: "Orbio Gateway", subtitle: () => "Cloud models · Orbio account", tab: "orbio", group: "private" },
  { route: "opengradient_private", title: "OpenGradient Private", subtitle: () => "Private relay · Account or key", tab: "opengradient", group: "private" },
  { route: "opengradient_verified", title: "OpenGradient Verified", subtitle: () => "Pay per message · Base $OPG", tab: "opengradient", group: "private" },
  { route: "pearl", title: "Pearl", subtitle: () => "Prepaid USD · Dynamic /models · Global/EU", tab: "pearl", group: "other" },
  { route: "prime_inference", title: "Prime", subtitle: () => "Prime Inference · API key", tab: "prime_inference", group: "other" },
  { route: "openrouter", title: "OpenRouter", subtitle: () => "Selected providers · API key", tab: "openrouter", group: "other" },
  { route: "engy", title: "Engy", subtitle: () => "No-logging & region options · API key", tab: "engy", group: "other" },
  { route: "deepinfra", title: "DeepInfra", subtitle: () => "Direct host · API key", tab: "deepinfra", group: "other" },
  { route: "akashml", title: "AkashML", subtitle: () => "Direct host · API key", tab: "akashml", group: "other" },
  { route: "malibu", title: "Malibu", subtitle: () => "Apple Silicon pool · 1M free tokens/day", tab: "malibu", group: "other" },
  { route: "gray", title: "MegaETH Gray.ai", subtitle: () => "Intel TDX gateway · gCREDIT on MegaETH", tab: "gray", group: "other" },
];

export const cloudTabForRoute = (route: CloudRoute): Exclude<CloudProviderTab, "wallets"> =>
  CLOUD_PROVIDERS.find((p) => p.route === route)?.tab ?? "near";

const mk = (
  isReady: boolean, actionLabel: string, creditsText: string, detail: string,
): CloudProviderItemState => ({ isReady, actionLabel, creditsText, detail });
const creditsOff = (what: string) =>
  mk(true, "Configure", "Credits off", `Turn on Show Credits to check ${what}`);
const apiKeyState = (has: boolean | undefined, name: string) =>
  has ? mk(true, "Configure", "API key", `${name} API key saved`)
    : mk(false, "Add key", "No key", `Add a ${name} API key in Cloud AI`);
const chainCheck = (c: ChainBalanceSummaryDto["chains"][number] | undefined, errMsg: string) =>
  c?.unavailable ? mk(false, "Configure", "Check failed", c.error ?? errMsg)
    : c?.hasBalance ? mk(true, "Configure", c.amountText, `Ready · ${c.amountText}`) : null;

export function evaluateCloudProviderState(
  route: CloudRoute,
  ctx: {
    state: Pick<AppStateSnapshot, "platform" | "venicePays"> & Partial<Pick<AppStateSnapshot, "chutesE2eeEnabled" | "surplusUncertainPayment">>;
    credentialsStatus: ProviderCredentialsStatusDto | null; phase3Status: Phase3RuntimeStatusDto | null;
    balances: ChainBalanceSummaryDto | null; veniceCredit: VeniceCreditBalanceDto | null;
    orbio: OrbioSuiteStatusDto | null; og: OgStatusLite | null; ogOpg: OgOpgLite | null;
    showCredits?: boolean;
  },
): CloudProviderItemState {
  const { state, credentialsStatus: creds, phase3Status: p3, balances, veniceCredit, orbio, og, ogOpg } = ctx;
  const creditsHidden = ctx.showCredits === false;
  const findChain = (...terms: string[]) =>
    balances?.chains.find((c) =>
      terms.some((t) => c.id.toLowerCase().includes(t) || c.name.toLowerCase().includes(t)),
    );

  const walletChainState = (opts: {
    terms: string[];
    creditsWhat: string;
    errMsg?: string;
    noWalletDetail?: string;
    unfundedAction: string;
    unfundedText?: (chain: ChainBalanceSummaryDto["chains"][number] | undefined) => string;
    unfundedDetail: string;
    skipHiddenCheck?: boolean;
  }): CloudProviderItemState => {
    if (!opts.skipHiddenCheck && creditsHidden && !balances) return creditsOff(opts.creditsWhat);
    const chain = findChain(...opts.terms);
    if (opts.errMsg) {
      const hit = chainCheck(chain, opts.errMsg);
      if (hit) return hit;
    } else if (chain?.hasBalance) {
      return mk(true, "Configure", chain.amountText, `Ready · ${chain.amountText}`);
    }
    if (opts.noWalletDetail && chain && !chain.address) {
      return mk(false, "Add wallet", "No wallet", opts.noWalletDetail);
    }
    const text = opts.unfundedText ? opts.unfundedText(chain) : (chain?.amountText ?? "$0.00");
    return mk(false, opts.unfundedAction, text, opts.unfundedDetail);
  };

  switch (route) {
    case "zkapi": {
      if (state.platform === "linux" || p3?.zkapiSupported === false) {
        return mk(false, "Configure", "Unavailable", "Anonymous Cloud is not available on this platform yet");
      }
      return walletChainState({
        terms: ["zkapi", "eth"], creditsWhat: "Anonymous Cloud ETH deposit",
        errMsg: "Could not check Anonymous Cloud deposit", unfundedAction: "Deposit",
        unfundedText: (c) => balances?.totalEthText ?? c?.amountText ?? "0 ETH",
        unfundedDetail: "Deposit ETH in Cloud AI to use Anonymous Cloud",
      });
    }
    case "near":
      return apiKeyState(creds?.hasNearKey, "NEAR AI");
    case "tempo":
      return walletChainState({
        terms: ["tempo", "boundless"], creditsWhat: "Tempo USDC.e balance",
        errMsg: "Could not read Boundless balance", noWalletDetail: "Create a Tempo wallet in Cloud AI",
        unfundedAction: "Fund", unfundedDetail: "Add Tempo USDC.e to use Boundless",
      });
    case "venice": {
      if (state.venicePays === "key") {
        if (!creds?.hasVeniceKey) return apiKeyState(false, "Venice");
        if (veniceCredit?.apiKeyStop) return mk(false, "Fix key", "Key error", veniceCredit.apiKeyStop);
        if (veniceCredit?.apiKeyCanSpend === false) return mk(false, "Fix key", "Denied", "Venice API key cannot spend");
        const diem = veniceCredit?.apiKeyDiem ?? 0, usd = veniceCredit?.apiKeyUsd ?? 0, bundled = veniceCredit?.apiKeyBundledCredits ?? 0;
        if (veniceCredit && veniceCredit.apiKeyDiem !== null && veniceCredit.apiKeyUsd !== null && diem <= 0 && usd <= 0 && bundled <= 0) {
          return mk(false, "Top up", "$0.00", "Venice account has 0 credits");
        }
        const parts = [
          diem > 0 ? `${diem.toFixed(2)} DIEM` : null,
          usd > 0 ? USD_FMT.format(usd) : bundled > 0 && diem <= 0 ? USD_FMT.format(bundled) : null,
        ].filter(Boolean) as string[];
        const creditsText = parts.length > 0 ? parts.join(" · ") : "API key";
        return mk(true, "Configure", creditsText, `Ready · ${creditsText}`);
      }
      if (creditsHidden && !veniceCredit && !balances) return creditsOff("Venice wallet balance");
      const walletUsd = veniceCredit?.walletCreditUsd ?? 0, baseMicro = veniceCredit?.walletBaseUsdcMicro ?? 0;
      if (walletUsd > 0) {
        const text = USD_FMT.format(walletUsd);
        return mk(true, "Configure", text, `Ready · ${text} Venice credit`);
      }
      if (baseMicro > 0) {
        const text = `${USD_FMT.format(baseMicro / 1_000_000)} Base`;
        return mk(true, "Top up", text, `${text} ready to top up Venice`);
      }
      return walletChainState({
        terms: ["venice"], creditsWhat: "Venice wallet balance", skipHiddenCheck: true,
        noWalletDetail: "Create a Venice Base wallet in Cloud AI",
        unfundedAction: "Fund", unfundedDetail: "Add Venice credit or Base USDC",
      });
    }
    case "surplus": {
      if (state.surplusUncertainPayment) {
        return mk(false, "Configure", "Pending", "Pending Surplus payment needs review before sending again");
      }
      if (creds?.hasSurplusKey) return apiKeyState(true, "Surplus");
      return walletChainState({
        terms: ["surplus"], creditsWhat: "Surplus Base USDC balance",
        unfundedAction: "Add key", unfundedText: (c) => c?.amountText ?? "No key",
        unfundedDetail: "Add a Surplus API key or fund Base USDC in Cloud AI",
      });
    }
    case "orbio_incognito":
    case "orbio_gateway": {
      const conn = orbio?.connection;
      if (conn?.state === "connected") {
        const bal = conn.keyInfo?.balanceUsd;
        const text = typeof bal === "number" && Number.isFinite(bal) ? USD_FMT.format(bal) : "Connected";
        if (bal != null && (!Number.isFinite(bal) || bal <= 0)) {
          return mk(false, "Fund", text, "Orbio account balance is $0.00");
        }
        if (route === "orbio_incognito" && orbio?.incognitoWorkerReady === false) {
          const detail = orbio.incognitoWorkerDetail ?? "Orbio Incognito worker not ready";
          return mk(false, "Configure", text, detail);
        }
        return mk(true, "Configure", text, `Ready · ${text}`);
      }
      if (conn?.state === "refreshUncertain") {
        return mk(false, "Reconnect", "Reconnect", "Orbio session needs reconnection");
      }
      if (creds?.configuredProviders?.includes(route)) {
        return mk(true, "Configure", "Connected", "Orbio account connected");
      }
      return mk(false, "Sign in", "Not signed in", "Sign in to Orbio in Cloud AI");
    }
    case "opengradient_private": {
      const ok = og
        ? og.authKind === "developerApiKey" || og.authKind === "chatSession"
        : Boolean(creds?.configuredProviders?.includes(route));
      if (!ok) return mk(false, "Sign in", "Not signed in", "Sign in or add an OpenGradient key in Cloud AI");
      const text = og?.authKind === "chatSession" ? "Signed in" : "API key";
      return mk(true, "Configure", text, `OpenGradient Private ready (${text})`);
    }
    case "opengradient_verified": {
      if (!og?.walletAddress && !creds?.configuredProviders?.includes(route)) {
        return mk(
          false, "Add wallet", "No wallet", "Create a Base $OPG wallet in Cloud AI",
        );
      }
      if (og?.paymentUncertainPending) {
        const disp = ogOpg?.opgBalanceDisplay ?? "Pending";
        return mk(false, "Configure", disp, "Pending $OPG payment needs review before sending again");
      }
      if (ogOpg) {
        const numeric = Number.parseFloat(ogOpg.opgBalanceDisplay.replaceAll(",", ""));
        const funded = Number.isFinite(numeric)
          ? numeric > 0 : Boolean(ogOpg.opgBalanceWei && ogOpg.opgBalanceWei !== "0");
        const disp = ogOpg.opgBalanceDisplay || "0 OPG";
        if (funded && ogOpg.hasMinimumGas) return mk(true, "Configure", disp, `Ready · ${disp}`);
        const msg = funded ? "Needs a small amount of Base ETH for network gas" : "Fund your Base $OPG wallet in Cloud AI";
        return mk(false, "Fund", disp, msg);
      }
      if (creditsHidden) return creditsOff("Base $OPG balance");
      return mk(false, "Configure", "Wallet ready", "Check Base $OPG balance in Cloud AI");
    }
    case "antseed":
      return mk(true, "Configure", "Local proxy", "Routes through local Antseed P2P buyer (127.0.0.1:8377)");
    case "blackthorn": {
      const hasKey = Boolean(creds?.configuredProviders?.includes("blackthorn"));
      return hasKey
        ? mk(true, "Configure", "GPU-CC + MPC", "Arcium Blackthorn key saved · local bridge 127.0.0.1:8000")
        : mk(false, "Add key", "No key", "Add an Arcium Blackthorn API key in Cloud AI -> Blackthorn");
    }
    case "gray": {
      const hasKey = Boolean(creds?.configuredProviders?.includes("gray"));
      return hasKey
        ? mk(true, "Configure", "TDX gateway", "MegaETH Gray.ai key saved · serving hosts see plaintext")
        : mk(false, "Add key", "No key", "Add a MegaETH Gray.ai API key in Cloud AI -> Gray.ai");
    }
    default:
      if (route === "chutes" && state.chutesE2eeEnabled) {
        return mk(false, "Configure", "E2EE blocked", "Chutes encrypted mode isn't ready yet — chat is blocked (501) until supported");
      }
      return apiKeyState(creds?.configuredProviders?.includes(route), DOOR_ROUTE_META[route].shortLabel);
  }
}
