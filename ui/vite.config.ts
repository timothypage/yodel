import solid from "vite-plugin-solid";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [solid()],
  // Where `devUrl` in tauri.conf.json expects it.
  server: { port: 5173, strictPort: true },
  test: {
    // The rest of `tests/` belongs to Playwright.
    include: ["src/**/*.test.ts"],
    environment: "node",
  },
});
