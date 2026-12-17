import type { CloudProviderTab } from "../lib/navigation";

type Provider = Exclude<CloudProviderTab, "wallets">;
export type IntegrationLogoId =
  | Provider | "pearl" | "darkbloom" | "antseed" | "taskmarket" | "visa" | "poidh" | "arkhai"
  | "yukon" | "bio" | "molecule" | "imd" | "monerium" | "privacyPools" | "railgun" | "zcash" | "tacit" | "techtree";

type LogoAssetSpec =
  | { file: string; mono?: true; tile?: "round" | "light" }
  | { light: string; dark: string };

const ASSETS: Partial<Record<IntegrationLogoId, LogoAssetSpec>> = {
  near: { file: "near.svg", tile: "round" },
  phala: { file: "phala.svg", tile: "round" },
  blackthorn: { file: "blackthorn.svg", tile: "round" },
  boundless: { file: "boundless.svg", mono: true },
  venice: { file: "venice.png", tile: "light" },
  surplus: { file: "surplus.png", tile: "light" },
  chutes: { file: "chutes.svg", mono: true },
  orbio: { file: "orbio.png" },
  opengradient: { light: "opengradient-light.svg", dark: "opengradient-dark.svg" },
  prime_inference: { file: "prime.svg", mono: true },
  openrouter: { light: "openrouter-light.svg", dark: "openrouter-dark.svg" },
  engy: { file: "engy.svg" },
  deepinfra: { file: "deepinfra.svg" },
  akashml: { file: "akashml.svg", mono: true },
  malibu: { file: "malibu.png", tile: "round" },
  gray: { file: "gray.svg", tile: "round" },
  pearl: { file: "pearl.svg", mono: true },
  darkbloom: { file: "darkbloom.svg" },
  antseed: { file: "antseed.svg", mono: true },
  taskmarket: { file: "taskmarket.svg", tile: "round" },
  visa: { file: "visa.svg", mono: true },
  poidh: { file: "poidh.png", tile: "round" },
  arkhai: { file: "arkhai.svg", mono: true },
  yukon: { file: "yukon.png", tile: "round" },
  bio: { file: "bio.png", tile: "round" },
  molecule: { file: "molecule.svg", mono: true },
  imd: { file: "imd.svg", tile: "light" },
  monerium: { file: "monerium.svg", tile: "round" },
  privacyPools: { file: "privacy-pools.svg", mono: true },
  railgun: { file: "railgun.png" },
  zcash: { file: "zcash.svg" },
  tacit: { file: "tacit.png", tile: "round" },
  techtree: { file: "techtree.svg", tile: "round" },
};

export const LOGO_ASSET_FILES: readonly string[] = Object.values(ASSETS).flatMap((spec) =>
  !spec ? [] : "file" in spec ? [spec.file] : [spec.light, spec.dark],
);

export function IntegrationLogo({ id, className = "h-[18px] w-[18px]" }: { id: IntegrationLogoId; className?: string }) {
  if (id === "zkapi") {
    return (
      <svg aria-hidden="true" viewBox="0 0 24 24" className={className} fill="currentColor">
        <circle cx="12" cy="12" r="9.6" fill="none" stroke="currentColor" strokeWidth="1.65" />
        <path d="M12 5.4L8.1 12.1L12 14.5L15.9 12.1L12 5.4Z" />
        <path opacity="0.65" d="M12 15.5L8.1 13.1L12 18.6L15.9 13.1L12 15.5Z" />
      </svg>
    );
  }
  const spec = ASSETS[id];
  if (!spec) return null;
  if ("light" in spec) {
    return (
      <>
        <img src={`/logos/${spec.light}`} alt="" aria-hidden="true" draggable={false} className={`${className} object-contain cloak-logo-light`} />
        <img src={`/logos/${spec.dark}`} alt="" aria-hidden="true" draggable={false} className={`${className} object-contain cloak-logo-dark`} />
      </>
    );
  }
  const tileCls = spec.tile === "light" ? "rounded-[22%] ring-1 ring-inset ring-black/10" : spec.tile === "round" ? "rounded-[22%]" : "";
  return (
    <img src={`/logos/${spec.file}`} alt="" aria-hidden="true" draggable={false} className={`${className} object-contain ${spec.mono ? "cloak-logo-mono" : ""} ${tileCls}`.trim()} />
  );
}

export function CloudProviderLogo({ id, className = "h-[18px] w-[18px]" }: { id: Provider; className?: string }) {
  return <IntegrationLogo id={id} className={className} />;
}
