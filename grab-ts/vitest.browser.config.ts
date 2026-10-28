import { defineConfig } from "vitest/config";
import { fileURLToPath } from "node:url";

export default defineConfig({
  resolve: {
    alias: {
      shadowdriver: fileURLToPath(new URL("../ts/mod.ts", import.meta.url)),
      "shadowdriver/protocol": fileURLToPath(new URL("../ts/src/protocol.generated.ts", import.meta.url)),
    },
  },
  test: {
    environment: "node",
    globals: true,
    include: ["tests/browser/**/*.ts"],
  },
});
