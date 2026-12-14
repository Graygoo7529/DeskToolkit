import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const rootDir = fileURLToPath(new URL(".", import.meta.url));

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    dedupe: ["react", "react-dom"],
    alias: {
      "@desktoolkit/ui": path.resolve(rootDir, "../ui/src"),
      "react": path.resolve(rootDir, "node_modules/react"),
      "react-dom": path.resolve(rootDir, "node_modules/react-dom"),
      "@tauri-apps/api": path.resolve(rootDir, "node_modules/@tauri-apps/api"),
    },
  },
  server: {
    port: 1442,
    strictPort: true,
    fs: {
      allow: [".."],
    },
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks: {
          katex: ["katex"],
          tiptap: [
            "@tiptap/core",
            "@tiptap/react",
            "@tiptap/starter-kit",
            "@tiptap/markdown",
          ],
        },
      },
    },
  },
});
