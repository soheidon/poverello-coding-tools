import { useTranslation } from "../../i18n";

/**
 * Complete list of i18n keys referenced by the Gateway API settings components.
 * When porting to another app, ensure these keys are provided by your translation hook or dictionary.
 */
export const REQUIRED_GATEWAY_API_I18N_KEYS = [
  "apiKeyPanel.badgeActive",
  "apiKeyPanel.collapse",
  "apiKeyPanel.customModel",
  "apiKeyPanel.customPlaceholder",
  "apiKeyPanel.edit",
  "apiKeyPanel.envVarErrorFormat",
  "apiKeyPanel.envVarLabel",
  "apiKeyPanel.errorStatus",
  "apiKeyPanel.gatewayFlash",
  "apiKeyPanel.gatewayHaiku",
  "apiKeyPanel.gatewayPro",
  "apiKeyPanel.glmKeyPlaceholder",
  "apiKeyPanel.glmModelUnavailableOnContract",
  "apiKeyPanel.header",
  "apiKeyPanel.kimiCodeNote",
  "apiKeyPanel.modelSaved",
  "apiKeyPanel.normalMode",
  "apiKeyPanel.notSet",
  "apiKeyPanel.ollamaLocal.advancedSettings",
  "apiKeyPanel.ollamaLocal.contextWindow",
  "apiKeyPanel.ollamaLocal.contextWindowPlaceholder",
  "apiKeyPanel.ollamaLocal.customModel",
  "apiKeyPanel.ollamaLocal.customModelPlaceholder",
  "apiKeyPanel.ollamaLocal.endpoint",
  "apiKeyPanel.ollamaLocal.fetchFailed",
  "apiKeyPanel.ollamaLocal.modelTag",
  "apiKeyPanel.ollamaLocal.noModelsFound",
  "apiKeyPanel.ollamaLocal.refresh",
  "apiKeyPanel.ollamaLocal.refreshing",
  "apiKeyPanel.ollamaLocal.thinking",
  "apiKeyPanel.ollamaLocal.thinkingEnabled",
  "apiKeyPanel.ollamaLocal.thinkingNormal",
  "apiKeyPanel.ollamaLocal.title",
  "apiKeyPanel.ollamaLocal.vision",
  "apiKeyPanel.ollamaLocal.visionOff",
  "apiKeyPanel.ollamaLocal.visionOn",
  "apiKeyPanel.reasoningEffort",
  "apiKeyPanel.reasoningEffortHigh",
  "apiKeyPanel.reasoningEffortLow",
  "apiKeyPanel.reasoningEffortMaxFixed",
  "apiKeyPanel.reasoningEffortMedium",
  "apiKeyPanel.reasoningEffortNotSentYet",
  "apiKeyPanel.reasoningEffortUnset",
  "apiKeyPanel.save",
  "apiKeyPanel.saveKey",
  "apiKeyPanel.savedStatus",
  "apiKeyPanel.savingStatus",
  "apiKeyPanel.set",
  "apiKeyPanel.setActive",
  "apiKeyPanel.thinkingMode",
  "apiKeyPanel.thinkingModeOn",
  "apiKeyPanel.thinkingOnly",
  "modelPricing.notes.kimiCodeSubscription",
  "openRouterModels.confirm",
  "openRouterModels.customModelPlaceholder",
  "openRouterModels.customModelShort",
  "openRouterModels.error",
  "openRouterModels.groupOtherModels",
  "openRouterModels.groupRouter",
  "openRouterModels.loading",
  "openRouterModels.reasoningExtraHigh",
  "openRouterModels.reasoningHigh",
  "openRouterModels.reasoningLow",
  "openRouterModels.reasoningMax",
  "openRouterModels.reasoningMedium",
  "openRouterModels.refresh",
  "openRouterModels.refreshing",
  "openRouterModels.saveFailed",
  "openRouterModels.saveOkRefreshFailed",
  "openRouterModels.saveOkRestartFailed",
  "openRouterModels.selectModel",
  "openRouterModels.selectVendor",
  "openRouterModels.thinkingMode",
  "openRouterProfile.addProfile",
  "openRouterProfile.deleteConfirmInactive",
  "openRouterProfile.deleteProfile",
  "openRouterProfile.dragHandle",
  "openRouterProfile.profileNamePlaceholder",
  "openRouterProfile.renameProfile",
  "openRouterProfile.showOnDashboard",
] as const;

export type GatewayApiI18nKey = (typeof REQUIRED_GATEWAY_API_I18N_KEYS)[number];

/**
 * Translation adapter for Gateway API settings.
 * When porting to another app, replace this hook with the target app's i18n hook
 * or a static dictionary lookup covering `REQUIRED_GATEWAY_API_I18N_KEYS`.
 */
export function useGatewayApiTranslation() {
  return useTranslation();
}
