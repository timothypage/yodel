import { defineConfig, devices } from "@playwright/test";

const PORT = 4317;

export default defineConfig({
  testDir: "tests",
  outputDir: "test-results",
  reporter: "list",
  use: {
    baseURL: `http://localhost:${PORT}`,
    trace: "retain-on-failure",
  },
  // The app runs in WebKitGTK, so other browsers would prove nothing.
  projects: [{ name: "webkit", use: { ...devices["Desktop Safari"] } }],
  webServer: {
    command: `npm run build && npm run build:fake && npx vite preview --port ${PORT} --strictPort`,
    url: `http://localhost:${PORT}`,
  },
});
