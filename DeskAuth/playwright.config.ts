import { defineConfig } from '@playwright/test'

const isCI = Boolean(process.env.CI)

export default defineConfig({
  testDir: './tests',
  fullyParallel: true,
  workers: isCI ? 2 : 3,
  use: {
    browserName: 'chromium',
    channel: 'msedge',
    baseURL: 'http://127.0.0.1:1433',
    viewport: { width: 1220, height: 840 },
    screenshot: 'only-on-failure',
    contextOptions: {
      reducedMotion: isCI ? 'reduce' : 'no-preference',
    },
    launchOptions: {
      args: [
        '--no-first-run',
        '--no-default-browser-check',
        '--disable-extensions',
        '--disable-background-networking',
        '--disable-sync',
      ],
    },
  },
  webServer: {
    command: isCI
      ? 'pnpm preview --host 127.0.0.1 --port 1433 --strictPort'
      : 'pnpm dev',
    url: 'http://127.0.0.1:1433',
    reuseExistingServer: !isCI,
  },
})
