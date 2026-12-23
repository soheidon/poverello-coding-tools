import { BUILTIN_OPENROUTER_MODELS } from "./builtinOpenRouter";

export interface ModelPricing {
  inputPerMillionUsd: number;
  outputPerMillionUsd: number;
  cachedInputPerMillionUsd?: number;
  regularInputPerMillionUsd?: number;
  regularOutputPerMillionUsd?: number;
  regularCachedInputPerMillionUsd?: number;
  pricingNoteKey?: string;
  pricingNoteKeys?: string[];
  verifiedAt: string;
  sourceUrl: string;
}

export const MODEL_PRICING: Record<string, ModelPricing> = {
  // ── Anthropic Direct ──
  "claude-opus-5-6": {
    inputPerMillionUsd: 4.00,
    outputPerMillionUsd: 20.00,
    cachedInputPerMillionUsd: 0.20,
    verifiedAt: "2026-12-23",
    sourceUrl: "https://www.anthropic.com/pricing",
  },
  "claude-sonnet-5-6": {
    inputPerMillionUsd: 2.00,
    outputPerMillionUsd: 10.00,
    cachedInputPerMillionUsd: 0.10,
    verifiedAt: "2026-12-23",
    sourceUrl: "https://www.anthropic.com/pricing",
  },

  // ── DeepSeek ──
  "deepseek-flash": {
    inputPerMillionUsd: 0.15,
    outputPerMillionUsd: 0.60,
    cachedInputPerMillionUsd: 0.003,
    pricingNoteKey: "modelPricing.notes.deepseekPeakValley",
    verifiedAt: "2026-09-10",
    sourceUrl: "https://api-docs.deepseek.com/quick_start/pricing",
  },
  "deepseek-v4-pro": {
    inputPerMillionUsd: 0.66,
    outputPerMillionUsd: 1.98,
    cachedInputPerMillionUsd: 0.022,
    pricingNoteKeys: [
      "modelPricing.notes.deepseekPeakValley",
      "modelPricing.notes.deepseekV4ProTransition",
    ],
    verifiedAt: "2026-10-19",
    sourceUrl: "https://api-docs.deepseek.com/quick_start/pricing",
  },
  "deepseek-v4-flash": {
    inputPerMillionUsd: 0.22,
    outputPerMillionUsd: 0.66,
    cachedInputPerMillionUsd: 0.007,
    pricingNoteKey: "modelPricing.notes.deepseekPeakValley",
    verifiedAt: "2026-08-14",
    sourceUrl: "https://api-docs.deepseek.com/quick_start/pricing",
  },
  "deepseek-v4-flash-vision-exp": {
    inputPerMillionUsd: 0.22,
    outputPerMillionUsd: 0.66,
    cachedInputPerMillionUsd: 0.007,
    pricingNoteKey: "modelPricing.notes.deepseekPeakValley",
    verifiedAt: "2026-08-21",
    sourceUrl: "https://api-docs.deepseek.com/quick_start/pricing",
  },

  // ── MiMo ──
  "mimo-v2.6-flash": {
    inputPerMillionUsd: 0.14,
    outputPerMillionUsd: 0.28,
    cachedInputPerMillionUsd: 0.0028,
    verifiedAt: "2026-09-22",
    sourceUrl: "https://dev.mi.com/mimo/api/pricing",
  },
  "mimo-v2.6-pro": {
    inputPerMillionUsd: 0.435,
    outputPerMillionUsd: 0.87,
    cachedInputPerMillionUsd: 0.0036,
    verifiedAt: "2026-09-22",
    sourceUrl: "https://dev.mi.com/mimo/api/pricing",
  },
  "mimo-v2.6-pro-ultraspeed": {
    inputPerMillionUsd: 4.35,
    outputPerMillionUsd: 8.70,
    cachedInputPerMillionUsd: 0.036,
    pricingNoteKey: "modelPricing.notes.mimoV26ProUltraSpeed",
    verifiedAt: "2026-09-22",
    sourceUrl: "https://dev.mi.com/mimo/api/pricing",
  },
  "mimo-v2.5-pro": {
    inputPerMillionUsd: 0.435,
    outputPerMillionUsd: 0.87,
    cachedInputPerMillionUsd: 0.0036,
    verifiedAt: "2026-07-17",
    sourceUrl: "https://dev.mi.com/mimo/api/pricing",
  },
  "mimo-v2.5-pro-ultraspeed": {
    inputPerMillionUsd: 1.305,
    outputPerMillionUsd: 2.61,
    cachedInputPerMillionUsd: 0.0108,
    pricingNoteKey: "modelPricing.notes.mimoV25ProUltraSpeed",
    verifiedAt: "2026-07-18",
    sourceUrl: "https://mimo.mi.com/models/en-US/mimo-v2.5-pro-ultraspeed",
  },
  "mimo-v2.5": {
    inputPerMillionUsd: 0.14,
    outputPerMillionUsd: 0.28,
    cachedInputPerMillionUsd: 0.0028,
    verifiedAt: "2026-07-17",
    sourceUrl: "https://dev.mi.com/mimo/api/pricing",
  },

  // ── MiniMax ──
  "MiniMax-M4": {
    inputPerMillionUsd: 0.80,
    outputPerMillionUsd: 3.10,
    cachedInputPerMillionUsd: 0.05,
    verifiedAt: "2026-12-23",
    sourceUrl: "https://platform.minimax.io/docs/pricing/overview.md",
  },
  "MiniMax-M4-Highspeed": {
    inputPerMillionUsd: 1.60,
    outputPerMillionUsd: 6.20,
    cachedInputPerMillionUsd: 0.10,
    verifiedAt: "2026-12-23",
    sourceUrl: "https://platform.minimax.io/docs/pricing/overview.md",
  },
  "MiniMax-M3.1-Flash": {
    inputPerMillionUsd: 0.15,
    outputPerMillionUsd: 0.60,
    cachedInputPerMillionUsd: 0.015,
    verifiedAt: "2026-12-23",
    sourceUrl: "https://platform.minimax.io/docs/pricing/overview.md",
  },
  "MiniMax-M3": {
    inputPerMillionUsd: 0.30,
    outputPerMillionUsd: 1.20,
    cachedInputPerMillionUsd: 0.06,
    pricingNoteKey: "modelPricing.notes.minimaxLongCtx",
    verifiedAt: "2026-10-13",
    sourceUrl: "https://www.minimaxi.com/document/price",
  },
  "MiniMax-M2.7": {
    inputPerMillionUsd: 0.30,
    outputPerMillionUsd: 1.20,
    cachedInputPerMillionUsd: 0.06,
    pricingNoteKey: "modelPricing.notes.minimaxLongCtx",
    verifiedAt: "2026-10-13",
    sourceUrl: "https://www.minimaxi.com/document/price",
  },
  "MiniMax-M2.7-highspeed": {
    inputPerMillionUsd: 0.60,
    outputPerMillionUsd: 2.40,
    cachedInputPerMillionUsd: 0.06,
    verifiedAt: "2026-10-13",
    sourceUrl: "https://www.minimaxi.com/document/price",
  },

  // ── Kimi / Moonshot ──
  // K3.2 Flash (pre-GA on PAYG Messages API); cache write: 5m $0.30 / 1h $0.60 per 1M tokens.
  "kimi-k3.2-flash": {
    inputPerMillionUsd: 0.30,
    outputPerMillionUsd: 1.20,
    cachedInputPerMillionUsd: 0.006,
    pricingNoteKey: "modelPricing.notes.kimiOfficialUsd",
    verifiedAt: "2026-12-23",
    sourceUrl: "https://platform.kimi.ai/docs/pricing/chat",
  },
  // K3.1 Pro / Highspeed use official USD list prices; cache writes are billed separately.
  "kimi-k3.1-pro": {
    inputPerMillionUsd: 2.00,
    outputPerMillionUsd: 10.00,
    cachedInputPerMillionUsd: 0.20,
    pricingNoteKey: "modelPricing.notes.kimiOfficialUsd",
    verifiedAt: "2026-12-23",
    sourceUrl: "https://platform.kimi.ai/",
  },
  "kimi-k3.1-pro-highspeed": {
    inputPerMillionUsd: 4.00,
    outputPerMillionUsd: 20.00,
    cachedInputPerMillionUsd: 0.20,
    pricingNoteKey: "modelPricing.notes.kimiOfficialUsd",
    verifiedAt: "2026-12-23",
    sourceUrl: "https://platform.kimi.ai/",
  },
  "kimi-k3": {
    inputPerMillionUsd: 3.00,
    outputPerMillionUsd: 15.00,
    cachedInputPerMillionUsd: 0.30,
    pricingNoteKey: "modelPricing.notes.kimiK3",
    verifiedAt: "2026-10-31",
    sourceUrl: "https://platform.moonshot.cn/docs/pricing",
  },
  "kimi-k2.7-code": {
    inputPerMillionUsd: 0.95,
    outputPerMillionUsd: 4.00,
    cachedInputPerMillionUsd: 0.19,
    verifiedAt: "2026-10-13",
    sourceUrl: "https://platform.moonshot.cn/docs/pricing",
  },
  "kimi-k2.7-code-highspeed": {
    inputPerMillionUsd: 1.90,
    outputPerMillionUsd: 8.00,
    cachedInputPerMillionUsd: 0.38,
    pricingNoteKey: "modelPricing.notes.kimiK27HighSpeed",
    verifiedAt: "2026-10-13",
    sourceUrl: "https://platform.moonshot.cn/docs/pricing",
  },
  "kimi-k2.6": {
    inputPerMillionUsd: 0.95,
    outputPerMillionUsd: 4.00,
    cachedInputPerMillionUsd: 0.16,
    verifiedAt: "2026-10-13",
    sourceUrl: "https://platform.moonshot.cn/docs/pricing",
  },

  // ── GLM (Z.ai Direct API) ──
  "zai:glm-5.4": {
    inputPerMillionUsd: 1.40,
    outputPerMillionUsd: 4.40,
    cachedInputPerMillionUsd: 0.26,
    verifiedAt: "2026-12-23",
    sourceUrl: "https://docs.z.ai/guides/overview/pricing",
  },
  "zai:glm-5.2": {
    inputPerMillionUsd: 1.40,
    outputPerMillionUsd: 4.40,
    cachedInputPerMillionUsd: 0.26,
    verifiedAt: "2026-10-12",
    sourceUrl: "https://docs.z.ai/guides/overview/pricing",
  },
  "zai:glm-5.3": {
    inputPerMillionUsd: 1.40,
    outputPerMillionUsd: 4.40,
    cachedInputPerMillionUsd: 0.26,
    verifiedAt: "2026-10-31",
    sourceUrl: "https://docs.z.ai/guides/overview/pricing",
  },
  "zai:glm-5.3-flash": {
    inputPerMillionUsd: 0.15,
    outputPerMillionUsd: 0.50,
    cachedInputPerMillionUsd: 0.03,
    verifiedAt: "2026-10-31",
    sourceUrl: "https://docs.z.ai/guides/overview/pricing",
  },
  "zai:glm-5.3-flashx": {
    inputPerMillionUsd: 0.37,
    outputPerMillionUsd: 1.25,
    cachedInputPerMillionUsd: 0.075,
    verifiedAt: "2026-10-31",
    sourceUrl: "https://docs.z.ai/guides/overview/pricing",
  },

  // ── OpenRouter built-in ── (single source of truth)
  ...Object.fromEntries(
    Object.entries(BUILTIN_OPENROUTER_MODELS)
      .filter(([, entry]) => entry.pricing != null)
      .map(([id, entry]) => [id, {
        inputPerMillionUsd: entry.pricing!.inputPerMillionUsd,
        outputPerMillionUsd: entry.pricing!.outputPerMillionUsd,
        cachedInputPerMillionUsd: entry.pricing!.cacheReadPerMillionUsd,
        regularInputPerMillionUsd: entry.pricing!.regularInputPerMillionUsd,
        regularOutputPerMillionUsd: entry.pricing!.regularOutputPerMillionUsd,
        regularCachedInputPerMillionUsd:
          entry.pricing!.regularCacheReadPerMillionUsd,
        pricingNoteKey: entry.pricingNoteKey,
        pricingNoteKeys: entry.pricingNoteKeys,
        verifiedAt: entry.pricingUpdatedAt,
        sourceUrl: "",
      }]),
  ),
};

export const PROVIDER_PRICE_ORDER = ["deepseek", "mimo", "zai", "minimax", "kimi", "openrouter"];
