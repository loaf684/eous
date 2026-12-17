import { create } from "zustand";

const BLUR_KEY = "zzmm.privacy.blur";

function readBlur(): boolean {
  try {
    return localStorage.getItem(BLUR_KEY) === "1";
  } catch {
    return false;
  }
}

interface PrivacyStore {
  /** When true, blurs mod preview thumbnails and galleries across Installed & Browse. */
  blurPreviews: boolean;
  setBlurPreviews: (enabled: boolean) => void;
  toggleBlurPreviews: () => void;
}

export const usePrivacyStore = create<PrivacyStore>((set, get) => ({
  blurPreviews: readBlur(),

  setBlurPreviews: (enabled) => {
    try {
      localStorage.setItem(BLUR_KEY, enabled ? "1" : "0");
    } catch {
      // ignore storage errors
    }
    set({ blurPreviews: enabled });
  },

  toggleBlurPreviews: () => {
    get().setBlurPreviews(!get().blurPreviews);
  },
}));
