import { describe, expect, it, vi } from "vitest";

vi.unmock("./builtinOpenRouter");

import { BUILTIN_OPENROUTER_MODELS } from "./builtinOpenRouter";
import { MODEL_PRICING } from "./modelPricing";

const GPT56_IDS = [
  "openai/gpt-5.6-sol",
  "openai/gpt-5.6-sol-pro",
  "openai/gpt-5.6-terra",
  "openai/gpt-5.6-terra-pro",
  "openai/gpt-5.6-luna",
  "openai/gpt-5.6-luna-pro",
] as const;

describe("GPT-5.6 production pricing data", () => {
  it("keeps every source regular-price tier complete", () => {
    for (const id of GPT56_IDS) {
      const pricing = BUILTIN_OPENROUTER_MODELS[id].pricing!;
      const regular = [
        pricing.regularInputPerMillionUsd,
        pricing.regularOutputPerMillionUsd,
        pricing.regularCacheReadPerMillionUsd,
      ];

      expect(regular.some((value) => value !== undefined)).toBe(
        regular.every((value) => value !== undefined),
      );
    }
  });

  it("defines the Sol Pro promotional prices and regular prices", () => {
    expect(
      BUILTIN_OPENROUTER_MODELS["openai/gpt-5.6-sol-pro"].pricing,
    ).toMatchObject({
      inputPerMillionUsd: 2.0,
      outputPerMillionUsd: 10.0,
      cacheReadPerMillionUsd: 0.2,
      regularInputPerMillionUsd: 4.0,
      regularOutputPerMillionUsd: 20.0,
      regularCacheReadPerMillionUsd: 0.4,
    });

    expect(MODEL_PRICING["openai/gpt-5.6-sol-pro"]).toMatchObject({
      inputPerMillionUsd: 2.0,
      outputPerMillionUsd: 10.0,
      cachedInputPerMillionUsd: 0.2,
      regularInputPerMillionUsd: 4.0,
      regularOutputPerMillionUsd: 20.0,
      regularCachedInputPerMillionUsd: 0.4,
    });
  });

  it("defines single-tier headline prices for Terra Pro and Luna Pro without promotional distortion", () => {
    expect(
      BUILTIN_OPENROUTER_MODELS["openai/gpt-5.6-terra-pro"].pricing,
    ).toEqual({
      inputPerMillionUsd: 2.0,
      outputPerMillionUsd: 12.0,
      cacheReadPerMillionUsd: 0.2,
    });
    expect(
      BUILTIN_OPENROUTER_MODELS["openai/gpt-5.6-luna-pro"].pricing,
    ).toEqual({
      inputPerMillionUsd: 0.2,
      outputPerMillionUsd: 1.2,
      cacheReadPerMillionUsd: 0.02,
    });
  });
});

describe("DeepSeek production pricing data", () => {
  it("defines Direct DeepSeek pricing for deepseek-flash", () => {
    const flash = MODEL_PRICING["deepseek-flash"];
    expect(flash).toBeDefined();
    expect(flash.inputPerMillionUsd).toBe(0.15);
    expect(flash.outputPerMillionUsd).toBe(0.60);
    expect(flash.cachedInputPerMillionUsd).toBe(0.003);
    expect(flash.pricingNoteKey).toBe("modelPricing.notes.deepseekPeakValley");
  });

  it("defines OpenRouter DeepSeek models in BUILTIN_OPENROUTER_MODELS and MODEL_PRICING", () => {
    const v41 = BUILTIN_OPENROUTER_MODELS["deepseek/deepseek-v4.1-flash"];
    expect(v41).toBeDefined();
    expect(v41.displayName).toBe("DeepSeek V4.1 Flash");
    expect(v41.pricing).toEqual({
      inputPerMillionUsd: 0.13,
      outputPerMillionUsd: 0.59,
      cacheReadPerMillionUsd: 0.002,
    });
    expect(v41.capabilities.supports_vision).toBe(true);
    expect(v41.capabilities.reasoningEffortOptions).toEqual(["low", "high", "max"]);

    const v411214 = BUILTIN_OPENROUTER_MODELS["deepseek/deepseek-v4.1-flash-1214"];
    expect(v411214).toBeDefined();
    expect(v411214.pricing).toEqual({
      inputPerMillionUsd: 0.15,
      outputPerMillionUsd: 0.6,
      cacheReadPerMillionUsd: 0.003,
    });

    const v4Flash0731 = BUILTIN_OPENROUTER_MODELS["deepseek/deepseek-v4-flash-0731"];
    expect(v4Flash0731).toBeDefined();
    expect(v4Flash0731.displayName).toBe("DeepSeek V4 Flash 0731");
    expect(v4Flash0731.pricing).toEqual({
      inputPerMillionUsd: 0.06,
      outputPerMillionUsd: 0.18,
      cacheReadPerMillionUsd: 0.015,
    });
    expect(v4Flash0731.capabilities.supports_vision).toBe(false);
    expect(v4Flash0731.capabilities.reasoningEffortOptions).toEqual(["high", "max"]);

    const v4Pro0813 = BUILTIN_OPENROUTER_MODELS["deepseek/deepseek-v4-pro-0813"];
    expect(v4Pro0813).toBeDefined();
    expect(v4Pro0813.displayName).toBe("DeepSeek V4 Pro 0813");
    expect(v4Pro0813.pricing).toEqual({
      inputPerMillionUsd: 0.66,
      outputPerMillionUsd: 1.98,
      cacheReadPerMillionUsd: 0.022,
    });
    expect(v4Pro0813.pricingNoteKeys).toEqual([
      "modelPricing.notes.openrouterPricing",
      "modelPricing.notes.deepseekPeakValley",
    ]);
    expect(v4Pro0813.capabilities.supports_vision).toBe(false);
    expect(v4Pro0813.capabilities.reasoningEffortOptions).toEqual(["high", "max"]);
  });

  it("defines identical pricing for deepseek-v4-flash and deepseek-v4-flash-vision-exp", () => {
    const flash = MODEL_PRICING["deepseek-v4-flash"];
    const vision = MODEL_PRICING["deepseek-v4-flash-vision-exp"];

    expect(flash).toBeDefined();
    expect(vision).toBeDefined();

    expect(vision.inputPerMillionUsd).toBe(flash.inputPerMillionUsd);
    expect(vision.outputPerMillionUsd).toBe(flash.outputPerMillionUsd);
    expect(vision.cachedInputPerMillionUsd).toBe(flash.cachedInputPerMillionUsd);
    expect(vision.pricingNoteKey).toBe(flash.pricingNoteKey);

    expect(vision.inputPerMillionUsd).toBe(0.22);
    expect(vision.outputPerMillionUsd).toBe(0.66);
    expect(vision.cachedInputPerMillionUsd).toBe(0.007);
  });
});

describe("Gemini 3.8 Flash production pricing data", () => {
  it("defines promotional pricing with regular prices", () => {
    const gemini38 = BUILTIN_OPENROUTER_MODELS["google/gemini-3.8-flash"];
    expect(gemini38).toBeDefined();
    expect(gemini38.displayName).toBe("Gemini 3.8 Flash");
    expect(gemini38.pricing).toEqual({
      inputPerMillionUsd: 0.825,
      outputPerMillionUsd: 4.125,
      cacheReadPerMillionUsd: 0.0825,
    });
    expect(gemini38.capabilities.forcedThinkingOptions).toEqual([
      "low",
      "medium",
      "high",
    ]);
  });
});

describe("MiMo V2.6 production pricing data", () => {
  it("defines Direct MiMo V2.6 pricing for flash, pro, and pro-ultraspeed", () => {
    const flash = MODEL_PRICING["mimo-v2.6-flash"];
    expect(flash).toBeDefined();
    expect(flash.inputPerMillionUsd).toBe(0.14);
    expect(flash.outputPerMillionUsd).toBe(0.28);
    expect(flash.cachedInputPerMillionUsd).toBe(0.0028);
    expect(flash.verifiedAt).toBe("2026-09-22");

    const pro = MODEL_PRICING["mimo-v2.6-pro"];
    expect(pro).toBeDefined();
    expect(pro.inputPerMillionUsd).toBe(0.435);
    expect(pro.outputPerMillionUsd).toBe(0.87);
    expect(pro.cachedInputPerMillionUsd).toBe(0.0036);
    expect(pro.verifiedAt).toBe("2026-09-22");

    const ultra = MODEL_PRICING["mimo-v2.6-pro-ultraspeed"];
    expect(ultra).toBeDefined();
    expect(ultra.inputPerMillionUsd).toBe(4.35);
    expect(ultra.outputPerMillionUsd).toBe(8.70);
    expect(ultra.cachedInputPerMillionUsd).toBe(0.036);
    // Each UltraSpeed generation carries its own note: the shared key used to
    // describe the V2.6 row as the V2.5 model at 3× standard pricing, while this
    // generation is 10× the V2.6 Pro price.
    expect(ultra.pricingNoteKey).toBe("modelPricing.notes.mimoV26ProUltraSpeed");
    expect(ultra.verifiedAt).toBe("2026-09-22");
  });

  it("retains legacy MiMo V2.5 pricing for backward compatibility", () => {
    expect(MODEL_PRICING["mimo-v2.5"]).toBeDefined();
    expect(MODEL_PRICING["mimo-v2.5-pro"]).toBeDefined();
    const legacyUltra = MODEL_PRICING["mimo-v2.5-pro-ultraspeed"];
    expect(legacyUltra).toBeDefined();
    expect(legacyUltra.pricingNoteKey).toBe("modelPricing.notes.mimoV25ProUltraSpeed");
  });
});

describe("GLM (Z.ai Direct API) pricing data", () => {
  it("defines Direct GLM pricing for all 4 models", () => {
    const glm52 = MODEL_PRICING["zai:glm-5.2"];
    expect(glm52).toBeDefined();
    expect(glm52.inputPerMillionUsd).toBe(1.40);
    expect(glm52.outputPerMillionUsd).toBe(4.40);
    expect(glm52.cachedInputPerMillionUsd).toBe(0.26);
    expect(glm52.verifiedAt).toBe("2026-10-12");
    expect(glm52.sourceUrl).toBe("https://docs.z.ai/guides/overview/pricing");
    expect(glm52.pricingNoteKey).toBeUndefined();

    const glm53 = MODEL_PRICING["zai:glm-5.3"];
    expect(glm53).toBeDefined();
    expect(glm53.inputPerMillionUsd).toBe(1.40);
    expect(glm53.outputPerMillionUsd).toBe(4.40);
    expect(glm53.cachedInputPerMillionUsd).toBe(0.26);
    expect(glm53.verifiedAt).toBe("2026-10-31");
    expect(glm53.sourceUrl).toBe("https://docs.z.ai/guides/overview/pricing");
    expect(glm53.pricingNoteKey).toBeUndefined();

    const flash = MODEL_PRICING["zai:glm-5.3-flash"];
    expect(flash).toBeDefined();
    expect(flash.inputPerMillionUsd).toBe(0.15);
    expect(flash.outputPerMillionUsd).toBe(0.50);
    expect(flash.cachedInputPerMillionUsd).toBe(0.03);
    expect(flash.verifiedAt).toBe("2026-10-31");
    expect(flash.sourceUrl).toBe("https://docs.z.ai/guides/overview/pricing");
    expect(flash.pricingNoteKey).toBeUndefined();

    const flashx = MODEL_PRICING["zai:glm-5.3-flashx"];
    expect(flashx).toBeDefined();
    expect(flashx.inputPerMillionUsd).toBe(0.37);
    expect(flashx.outputPerMillionUsd).toBe(1.25);
    expect(flashx.cachedInputPerMillionUsd).toBe(0.075);
    expect(flashx.verifiedAt).toBe("2026-10-31");
    expect(flashx.sourceUrl).toBe("https://docs.z.ai/guides/overview/pricing");
    expect(flashx.pricingNoteKey).toBeUndefined();
  });

  it("keeps direct GLM namespace isolated from OpenRouter models", () => {
    // Direct entries use zai: prefix
    expect(MODEL_PRICING["zai:glm-5.4"]).toBeDefined();
    expect(MODEL_PRICING["zai:glm-5.4"]).toMatchObject({
      inputPerMillionUsd: 1.40,
      outputPerMillionUsd: 4.40,
      cachedInputPerMillionUsd: 0.26,
      verifiedAt: "2026-12-23",
    });
    expect(MODEL_PRICING["zai:glm-5.3"]).toBeDefined();
    // Non-prefixed raw ID is not directly in MODEL_PRICING
    expect(MODEL_PRICING["glm-5.3"]).toBeUndefined();
    expect(MODEL_PRICING["glm-5.4"]).toBeUndefined();
  });
});

describe("GPT-6 and GPT-6.1 OpenRouter pricing data", () => {
  it("defines Sol and Sol Pro pricing for GPT-6.1", () => {
    const sol = MODEL_PRICING["openai/gpt-6.1-sol"];
    expect(sol).toBeDefined();
    expect(sol.inputPerMillionUsd).toBe(2.00);
    expect(sol.outputPerMillionUsd).toBe(10.00);
    expect(sol.cachedInputPerMillionUsd).toBe(0.10);
    expect(sol.verifiedAt).toBe("2026-10-13");

    const solPro = MODEL_PRICING["openai/gpt-6.1-sol-pro"];
    expect(solPro).toBeDefined();
    expect(solPro.inputPerMillionUsd).toBe(2.00);
    expect(solPro.outputPerMillionUsd).toBe(10.00);
    expect(solPro.cachedInputPerMillionUsd).toBe(0.10);
  });

  it("defines Sol, Sol Pro, Luna, and Luna Pro pricing for GPT-6", () => {
    const sol = MODEL_PRICING["openai/gpt-6-sol"];
    expect(sol).toBeDefined();
    expect(sol.inputPerMillionUsd).toBe(2.00);
    expect(sol.outputPerMillionUsd).toBe(10.00);
    expect(sol.cachedInputPerMillionUsd).toBe(0.20);

    const solPro = MODEL_PRICING["openai/gpt-6-sol-pro"];
    expect(solPro).toBeDefined();
    expect(solPro.inputPerMillionUsd).toBe(2.00);
    expect(solPro.outputPerMillionUsd).toBe(10.00);
    expect(solPro.cachedInputPerMillionUsd).toBe(0.20);

    const luna = MODEL_PRICING["openai/gpt-6-luna"];
    expect(luna).toBeDefined();
    expect(luna.inputPerMillionUsd).toBe(0.10);
    expect(luna.outputPerMillionUsd).toBe(0.50);
    expect(luna.cachedInputPerMillionUsd).toBe(0.01);

    const lunaPro = MODEL_PRICING["openai/gpt-6-luna-pro"];
    expect(lunaPro).toBeDefined();
    expect(lunaPro.inputPerMillionUsd).toBe(0.10);
    expect(lunaPro.outputPerMillionUsd).toBe(0.50);
    expect(lunaPro.cachedInputPerMillionUsd).toBe(0.01);
  });
});

describe("OpenRouter GLM 5.3 Flash promotional pricing", () => {
  it("defines updated 2026-12-23 prices for z-ai/glm-5.3-flash", () => {
    const flash = BUILTIN_OPENROUTER_MODELS["z-ai/glm-5.3-flash"];
    expect(flash).toBeDefined();
    expect(flash.pricing).toMatchObject({
      inputPerMillionUsd: 0.11,
      outputPerMillionUsd: 0.6,
      cacheReadPerMillionUsd: 0.02,
    });
    expect(MODEL_PRICING["z-ai/glm-5.3-flash"]).toMatchObject({
      inputPerMillionUsd: 0.11,
      outputPerMillionUsd: 0.6,
      cachedInputPerMillionUsd: 0.02,
    });
  });
});

describe("MiniMax M2.7 and Kimi K2.7 Code direct pricing", () => {
  it("defines standard PAYG pricing for MiniMax M2.7 and Kimi K2.7 Code", () => {
    const m27 = MODEL_PRICING["MiniMax-M2.7"];
    expect(m27).toBeDefined();
    expect(m27.inputPerMillionUsd).toBe(0.30);
    expect(m27.outputPerMillionUsd).toBe(1.20);
    expect(m27.cachedInputPerMillionUsd).toBe(0.06);
    expect(m27.verifiedAt).toBe("2026-10-13");

    const k27 = MODEL_PRICING["kimi-k2.7-code"];
    expect(k27).toBeDefined();
    expect(k27.inputPerMillionUsd).toBe(0.95);
    expect(k27.outputPerMillionUsd).toBe(4.00);
    expect(k27.cachedInputPerMillionUsd).toBe(0.19);
    expect(k27.verifiedAt).toBe("2026-10-13");
  });
});

export { GPT56_IDS };

// This file intentionally imports the production modules directly; it must not use the global builtinOpenRouter test mock.

describe("v0.25.3 additions in MODEL_PRICING", () => {
  it("defines PAYG pricing for MiniMax-M4, MiniMax-M3.1-Flash, kimi-k3.1-pro, and kimi-k3.1-pro-highspeed", () => {
    const m4 = MODEL_PRICING["MiniMax-M4"];
    expect(m4).toBeDefined();
    expect(m4.inputPerMillionUsd).toBe(0.8);
    expect(m4.outputPerMillionUsd).toBe(3.1);
    expect(m4.cachedInputPerMillionUsd).toBe(0.05);
    expect(m4.verifiedAt).toBe("2026-12-23");

    const m4hs = MODEL_PRICING["MiniMax-M4-Highspeed"];
    expect(m4hs).toBeDefined();
    expect(m4hs.inputPerMillionUsd).toBe(1.6);
    expect(m4hs.outputPerMillionUsd).toBe(6.2);
    expect(m4hs.cachedInputPerMillionUsd).toBe(0.1);
    expect(m4hs.verifiedAt).toBe("2026-12-23");

    const m31 = MODEL_PRICING["MiniMax-M3.1-Flash"];
    expect(m31).toBeDefined();
    expect(m31.inputPerMillionUsd).toBe(0.15);
    expect(m31.outputPerMillionUsd).toBe(0.60);
    expect(m31.cachedInputPerMillionUsd).toBe(0.015);
    expect(m31.verifiedAt).toBe("2026-12-23");

    const k31 = MODEL_PRICING["kimi-k3.1-pro"];
    expect(k31).toBeDefined();
    expect(k31.inputPerMillionUsd).toBe(2.0);
    expect(k31.outputPerMillionUsd).toBe(10.0);
    expect(k31.cachedInputPerMillionUsd).toBe(0.2);
    expect(k31.pricingNoteKey).toBe("modelPricing.notes.kimiOfficialUsd");
    expect(k31.verifiedAt).toBe("2026-12-23");

    const k31hs = MODEL_PRICING["kimi-k3.1-pro-highspeed"];
    expect(k31hs).toBeDefined();
    expect(k31hs.inputPerMillionUsd).toBe(4.0);
    expect(k31hs.outputPerMillionUsd).toBe(20.0);
    expect(k31hs.cachedInputPerMillionUsd).toBe(0.2);
    expect(k31hs.pricingNoteKey).toBe("modelPricing.notes.kimiOfficialUsd");
    expect(k31hs.verifiedAt).toBe("2026-12-23");
  });

  it("ensures Kimi Code models are excluded from PAYG MODEL_PRICING", () => {
    expect(MODEL_PRICING["k3.1-pro"]).toBeUndefined();
    expect(MODEL_PRICING["k3.1-pro-highspeed"]).toBeUndefined();
    expect(MODEL_PRICING["kimi-code:k3.1-pro"]).toBeUndefined();
    expect(MODEL_PRICING["kimi-code:k3.1-pro-highspeed"]).toBeUndefined();
  });

  it("ensures both shared pricing notes exist across all 8 languages", async () => {
    const locales = ["de", "en", "es", "fr", "ja", "ko", "zh-CN", "zh-TW"];
    for (const locale of locales) {
      const langModule = await import(`../i18n/lang/${locale}.ts`);
      const dict = langModule.translations;
      expect(dict["modelPricing.notes.cnyReference"]).toBeTruthy();
      expect(dict["modelPricing.notes.openrouterDynamicPricing"]).toBeTruthy();
    }
  });
});

describe("v0.25.4 GPT-6.1 Terra and Terra Pro additions", () => {
  it("defines standard OpenRouter pricing for openai/gpt-6.1-terra and openai/gpt-6.1-terra-pro", () => {
    const terra = MODEL_PRICING["openai/gpt-6.1-terra"];
    expect(terra).toBeDefined();
    expect(terra.inputPerMillionUsd).toBe(1.0);
    expect(terra.outputPerMillionUsd).toBe(5.0);
    expect(terra.cachedInputPerMillionUsd).toBe(0.05);
    expect(terra.pricingNoteKeys).toContain("modelPricing.notes.gpt61TerraLongContext");
    expect(terra.verifiedAt).toBe("2026-12-23");

    const terraPro = MODEL_PRICING["openai/gpt-6.1-terra-pro"];
    expect(terraPro).toBeDefined();
    expect(terraPro.inputPerMillionUsd).toBe(1.0);
    expect(terraPro.outputPerMillionUsd).toBe(5.0);
    expect(terraPro.cachedInputPerMillionUsd).toBe(0.05);
    expect(terraPro.pricingNoteKeys).toContain("modelPricing.notes.gpt61TerraLongContext");
    expect(terraPro.pricingNoteKeys).toContain("modelPricing.notes.gpt61TerraProReasoning");
    expect(terraPro.verifiedAt).toBe("2026-12-23");
  });

  it("ensures Terra pricing notes exist across all 8 languages", async () => {
    const locales = ["de", "en", "es", "fr", "ja", "ko", "zh-CN", "zh-TW"];
    for (const locale of locales) {
      const langModule = await import(`../i18n/lang/${locale}.ts`);
      const dict = langModule.translations;
      expect(dict["modelPricing.notes.gpt61TerraLongContext"]).toBeTruthy();
      expect(dict["modelPricing.notes.gpt61TerraProReasoning"]).toBeTruthy();
    }
  });
});

describe("Tencent Hy4 OpenRouter pricing", () => {
  it("defines 2026-12-23 pricing for tencent/hy4", () => {
    const hy4 = MODEL_PRICING["tencent/hy4"];
    expect(hy4).toBeDefined();
    expect(hy4.inputPerMillionUsd).toBe(0.417);
    expect(hy4.outputPerMillionUsd).toBe(1.2505);
    expect(hy4.cachedInputPerMillionUsd).toBe(0.021);
    expect(hy4.verifiedAt).toBe("2026-12-23");

    const builtinEntry = BUILTIN_OPENROUTER_MODELS["tencent/hy4"];
    expect(builtinEntry).toBeDefined();
    expect(builtinEntry.pricing).toMatchObject({
      inputPerMillionUsd: 0.417,
      outputPerMillionUsd: 1.2505,
      cacheReadPerMillionUsd: 0.021,
    });
  });
});

describe("Kimi K3.2 Flash pricing", () => {
  it("defines PAYG USD pricing summing to $1.506 per 1M input/output/cache-read and excludes Kimi Code", () => {
    const k32 = MODEL_PRICING["kimi-k3.2-flash"];
    expect(k32).toBeDefined();
    expect(k32.inputPerMillionUsd).toBe(0.30);
    expect(k32.outputPerMillionUsd).toBe(1.20);
    expect(k32.cachedInputPerMillionUsd).toBe(0.006);
    expect(k32.verifiedAt).toBe("2026-12-23");
    expect(k32.sourceUrl).toBe("https://platform.kimi.ai/docs/pricing/chat");
    const total = k32.inputPerMillionUsd + k32.outputPerMillionUsd + (k32.cachedInputPerMillionUsd ?? 0);
    expect(total).toBeCloseTo(1.506, 6);
    expect(MODEL_PRICING["k3.2-flash"]).toBeUndefined();
    expect(MODEL_PRICING["kimi-code:k3.2-flash"]).toBeUndefined();
  });
});
