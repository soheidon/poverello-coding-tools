import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig(async () => ({
  plugins: [react()],
  clearScreen: false,
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes("node_modules")) {
            const m = id.match(/node_modules[/\\](@[^/\\]+[/\\][^/\\]+|[^/\\]+)/);
            if (m) {
              return `vendor-${m[1].replace(/[@/\\]/g, "-")}`;
            }
            return "vendor";
          }
          if (id.includes("i18n")) {
            const langMatch = id.match(/i18n[/\\]lang[/\\]([^/\\]+)\.ts$/);
            if (langMatch) {
              return `i18n-${langMatch[1]}`;
            }
            return "i18n";
          }
          const compMatch = id.match(/src[/\\]components[/\\]([^/\\]+)\.tsx$/);
          if (compMatch) {
            return `comp-${compMatch[1]}`;
          }
        },
      },
    },
  },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
}));