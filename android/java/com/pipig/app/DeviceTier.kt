package com.pipig.app

import android.os.Build
import android.util.Log

/**
 * Device capability tiers — the commercial reality is that GenieX's NPU
 * path only works on Snapdragon 8 Elite (SM8750) / 8 Elite Gen 5 (SM8850).
 * Everything else needs a degraded path instead of silently failing:
 *
 *  NPU   — flagship Snapdragon: full on-device stack (4B text, VL-4B, ASR)
 *  GPU   — other Snapdragon: Adreno OpenCL path, smaller text model (1.7B),
 *          audio/vision best-effort; cloud preferred when configured
 *  CLOUD — non-Snapdragon: no GenieX at all; cloud-only when a key is
 *          configured, otherwise the pig explains it can't think yet
 *
 * Detection is heuristic (Build.SOC_MODEL on API 31+, Build.HARDWARE
 * fallback) — verified on-device behavior still decides the final fallback
 * (model load failure already degrades per-brain).
 */
object DeviceTier {
    private const val TAG = "PiPigTier"

    enum class Tier { NPU, GPU, CLOUD }

    val tier: Tier by lazy { detect().also { Log.i(TAG, "device tier: $it (soc=$socModel, hw=${Build.HARDWARE})") } }

    val socModel: String by lazy {
        if (Build.VERSION.SDK_INT >= 31) Build.SOC_MODEL else ""
    }

    private fun detect(): Tier {
        val soc = socModel.uppercase()
        val hw = Build.HARDWARE.uppercase()
        // flagship Hexagon (HTP v79/v81) — the GenieX-verified chips
        if (soc.contains("SM8750") || soc.contains("SM8850") ||
            soc.contains("8 ELITE") || hw.contains("SM8750") || hw.contains("SM8850")) {
            return Tier.NPU
        }
        // other Qualcomm SoCs: Adreno GPU via OpenCL is the realistic path
        if (soc.contains("SM") || soc.contains("QCOM") || soc.contains("SNAPDRAGON") ||
            hw.contains("QCOM") || hw.contains("MT") == false && hw.contains("SM")) {
            return Tier.GPU
        }
        return Tier.CLOUD
    }

    /** compute_unit for GenieX builders on this device (null = NPU default). */
    val computeUnit: String? get() = when (tier) {
        Tier.NPU -> null
        Tier.GPU -> "gpu"
        Tier.CLOUD -> "cpu" // never actually loaded; brains skip init on CLOUD
    }

    /** Text model sized for the tier: 4B on NPU, 1.7B on GPU. */
    val textModel: String get() = when (tier) {
        Tier.NPU -> "unsloth/Qwen3-4B-Instruct-2507-GGUF"
        else -> "unsloth/Qwen3-1.7B-GGUF"
    }

    /** Whether on-device brains should even try to initialize. */
    val onDeviceCapable: Boolean get() = tier != Tier.CLOUD

    /** Cloud should be the FIRST choice (not just fallback) on this tier. */
    val cloudFirst: Boolean get() = tier != Tier.NPU
}