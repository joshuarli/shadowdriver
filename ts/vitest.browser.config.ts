import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "node",
    globals: true,
    include: ["tests/browser/**/*.ts"],
    testTimeout: 600_000,
  },
});
