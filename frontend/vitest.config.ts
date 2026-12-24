import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.ts"],
    // Only for tests that hang. The first use of a locale makes Node read its data from the disk, which took 10 s
    // on the CI runner while the image was being built beside it: more than the usual 5 s.
    testTimeout: 120_000,
  },
});
