import { defineConfig } from "vite";
import { resolve } from "node:path";
import { copyFileSync, mkdirSync, readdirSync } from "node:fs";

function copyStaticExtensionAssets() {
  return {
    name: "copy-extension-assets",
    closeBundle() {
      const distDir = resolve(__dirname, "dist");
      mkdirSync(resolve(distDir, "icons"), { recursive: true });
      copyFileSync(resolve(__dirname, "manifest.json"), resolve(distDir, "manifest.json"));
      for (const file of readdirSync(resolve(__dirname, "icons"))) {
        if (file.endsWith(".png")) {
          copyFileSync(resolve(__dirname, "icons", file), resolve(distDir, "icons", file));
        }
      }
    },
  };
}

export default defineConfig({
  plugins: [copyStaticExtensionAssets()],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    rollupOptions: {
      input: {
        background: resolve(__dirname, "src/background.ts"),
        content: resolve(__dirname, "src/content.ts"),
        "media-hook": resolve(__dirname, "src/media-hook.ts"),
        popup: resolve(__dirname, "src/popup/popup.html"),
        options: resolve(__dirname, "src/options/options.html"),
      },
      output: {
        entryFileNames: (chunk) => {
          if (
            chunk.name === "background" ||
            chunk.name === "content" ||
            chunk.name === "media-hook"
          ) {
            return "[name].js";
          }
          return "assets/[name].js";
        },
        chunkFileNames: "assets/[name].js",
        assetFileNames: "assets/[name].[ext]",
      },
    },
  },
});
