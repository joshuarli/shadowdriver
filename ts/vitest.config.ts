import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "node",
    globals: true,
    include: ["tests/**/*_test.ts", "tests/**/*.test.ts"],
    exclude: ["tests/browser/**"],
    maxWorkers: 4,
    testTimeout: 10_000,
  },
});
