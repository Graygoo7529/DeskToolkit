import { defineConfig } from '@playwright/test'

const isCI = Boolean(process.env.CI)

export default defineConfig({
  testDir: './tests',
  fullyParallel: true,
  // Avoid concurrent Edge cold starts on the Windows runner.
  workers: isCI ? 1 : 3,
  use: {
    browserName: 'chromium',
    channel: 'msedge',
    baseURL: 'http://127.0.0.1:1431',
    viewport: { width: 1180, height: 800 },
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
      ? 'pnpm preview --host 127.0.0.1 --port 1431 --strictPort'
      : 'pnpm dev --configLoader runner --host 127.0.0.1 --port 1431',
    url: 'http://127.0.0.1:1431',
    reuseExistingServer: !isCI,
  },
})
