import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "node",
    globals: true,
    include: ["tests/**/*.test.ts"],
    maxWorkers: 4,
    testTimeout: 10_000,
  },
});
