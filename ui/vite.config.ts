import solid from "vite-plugin-solid";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [solid()],
  test: {
    // The rest of `tests/` belongs to Playwright.
    include: ["src/**/*.test.ts"],
    environment: "node",
  },
});
