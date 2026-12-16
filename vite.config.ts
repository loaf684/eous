import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  // Tauri prints the Rust compiler output in the same terminal; clearing the
  // screen would wipe it.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    // Windows 10/11 ships WebView2 (Chromium 105+); no need to downlevel further.
    target: "chrome105",
    sourcemap: false,
    // `three-core` is ~688 kB minified as a single indivisible upstream bundle
    // and only loads lazily when the user opens a 3D preview.
    chunkSizeWarningLimit: 750,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes("node_modules")) return undefined;
          // Keep meshopt's Wasm decoder as its own lazy dynamic chunk.
          if (id.includes("meshopt_decoder")) return undefined;
          if (id.includes("/three/build/") || id.includes("\\three\\build\\")) {
            return "three-core";
          }
          if (
            id.includes("@react-three") ||
            id.includes("three-stdlib") ||
            id.includes("troika") ||
            id.includes("maath") ||
            id.includes("suspend-react")
          ) {
            return "r3f-drei";
          }
          if (
            id.includes("/react/") ||
            id.includes("\\react\\") ||
            id.includes("react-dom") ||
            id.includes("react-router") ||
            id.includes("scheduler") ||
            id.includes("zustand")
          ) {
            return "react-vendor";
          }
          if (id.includes("lucide-react")) {
            return "icons";
          }
          return undefined;
        },
      },
    },
  },
});
