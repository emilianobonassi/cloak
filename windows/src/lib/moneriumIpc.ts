import { cloakIpc } from "./ipc";
import type {
  MoneriumAccountKind,
  MoneriumChain,
  MoneriumDailySpendSummaryDto,
  MoneriumEnvironment,
  MoneriumJournalDto,
  MoneriumOAuthStartDto,
  MoneriumOrderDraftDto,
  MoneriumOrderIntentDto,
  MoneriumPreparedOrderDto,
  MoneriumSessionStatusDto,
  MoneriumSiweChallengeDto,
  MoneriumStatusDto,
} from "./monerium";

export const moneriumIpc = {
  status: (env: MoneriumEnvironment, productionOptedIn: boolean) =>
    cloakIpc.moneriumAction<MoneriumStatusDto>("status", {
      environment: env,
      productionOptedIn,
    }),
  reconcileStartup: (env: MoneriumEnvironment) =>
    cloakIpc.moneriumAction<{ reconciledCount: number }>("reconcile_startup", {
      environment: env,
    }),
  startOAuth: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    clientId?: string;
    email?: string;
    skipKycSandbox?: boolean;
  }) => cloakIpc.moneriumAction<MoneriumOAuthStartDto>("start_oauth", params),
  completeOAuth: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    state: string;
    code: string;
  }) =>
    cloakIpc.moneriumAction<MoneriumSessionStatusDto>("complete_oauth", params),
  disconnect: (environment: MoneriumEnvironment) =>
    cloakIpc.moneriumAction<MoneriumSessionStatusDto>("disconnect", {
      environment,
    }),
  buildSiweLink: (params: {
    environment: MoneriumEnvironment;
    chain: MoneriumChain;
    address: string;
  }) =>
    cloakIpc.moneriumAction<MoneriumSiweChallengeDto>("build_siwe_link", params),
  linkAddress: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    profileId: string;
    chain: MoneriumChain;
    address: string;
    signature: string;
  }) => cloakIpc.moneriumAction<Record<string, unknown>>("link_address", params),
  provisionIban: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    chain: MoneriumChain;
    address: string;
  }) => cloakIpc.moneriumAction<Record<string, unknown>>("provision_iban", params),
  sync: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    fallbackAddress?: string;
  }) =>
    cloakIpc.moneriumAction<{
      snapshot: Record<string, unknown>;
      journal: MoneriumJournalDto;
    }>("sync", params),
  prepareOrder: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    chain: MoneriumChain;
    accountKind: MoneriumAccountKind;
    sourceAddress: string;
    recipientName: string;
    recipientIban: string;
    amountEur: string;
    memo?: string;
    sourceDraftId?: string;
  }) =>
    cloakIpc.moneriumAction<MoneriumPreparedOrderDto>("prepare_order", params),
  executeOrder: (params: {
    environment: MoneriumEnvironment;
    productionOptedIn: boolean;
    intentId: string;
    signature: string;
    riskAcknowledged: boolean;
    submitRemote?: boolean;
  }) =>
    cloakIpc.moneriumAction<{
      intent: MoneriumOrderIntentDto;
      submittedRemote: boolean;
    }>("execute_order", params),
  dismissDraft: (environment: MoneriumEnvironment, draftId: string) =>
    cloakIpc.moneriumAction<MoneriumOrderDraftDto>("dismiss_draft", {
      environment,
      draftId,
    }),
  clearHistory: (environment: MoneriumEnvironment) =>
    cloakIpc.moneriumAction<MoneriumJournalDto>("clear_history", { environment }),
  updateDailyLimit: (environment: MoneriumEnvironment, limitEur: string) =>
    cloakIpc.moneriumAction<MoneriumDailySpendSummaryDto>("update_daily_limit", {
      environment,
      limitEur,
    }),
};
