import { defineConfig } from "@playwright/test";

const isCI = Boolean(process.env.CI);

export default defineConfig({
  testDir: "./tests",
  fullyParallel: true,
  workers: 2,
  use: {
    browserName: "chromium",
    channel: "msedge",
    baseURL: "http://127.0.0.1:1442",
    viewport: { width: 1260, height: 820 },
    screenshot: "only-on-failure",
    contextOptions: {
      reducedMotion: isCI ? "reduce" : "no-preference",
    },
    launchOptions: {
      args: [
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-sync",
      ],
    },
  },
  webServer: {
    command: isCI
      ? "pnpm preview --host 127.0.0.1 --port 1442 --strictPort"
      : "pnpm dev --host 127.0.0.1",
    url: "http://127.0.0.1:1442",
    reuseExistingServer: !isCI,
  },
});

