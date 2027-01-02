import { defineConfig } from "vite";

// Builds the fake backend into one script, which Playwright runs before the
// page's own. Keeping it apart means that the tests use the real build as it is,
// and that the fake can't end up in it.
export default defineConfig({
  build: {
    outDir: "dist-fake",
    lib: {
      entry: "tests/fake-backend.ts",
      formats: ["iife"],
      name: "yodelFake",
      fileName: () => "fake-backend.js",
    },
  },
});
