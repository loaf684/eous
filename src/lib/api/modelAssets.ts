import { call } from "@/lib/api/client";
import type { ModelAssetsStatus } from "@/types/modelAssets";

export const modelAssetsApi = {
  status(): Promise<ModelAssetsStatus> {
    return call<ModelAssetsStatus>("model_assets_status");
  },

  /** Fetch the upstream index. `force` re-downloads a matching commit. */
  sync(force = false): Promise<ModelAssetsStatus> {
    return call<ModelAssetsStatus>("sync_model_assets", { force });
  },
};