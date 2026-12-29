import { defineConfig, devices } from '@playwright/test';

// The pages have to be built before: `trunk build --release` in each of `pages/`.
const PORT = Number(process.env.E2E_PORT ?? 18610);

export default defineConfig({
  testDir: 'tests',
  forbidOnly: true,
  timeout: 45_000,
  expect: { timeout: 10_000 },
  use: { baseURL: `http://127.0.0.1:${PORT}`, trace: 'retain-on-failure' },
  projects: [
    { name: 'desktop', use: { ...devices['Desktop Chrome'] } },
    { name: 'phone', use: { ...devices['Pixel 7'] } },
    // The kind of browser that every iPhone and iPad has. The one here is made for Linux and has no decoder
    // for the live picture.
    { name: 'webkit', use: { ...devices['iPhone 15'] }, testMatch: /(listen|page|plain|state)\.spec\.ts/ },
  ],
  webServer: {
    command: `cargo run --locked -p serve-pages -- ${PORT}`,
    url: `http://127.0.0.1:${PORT}/`,
    timeout: 120_000,
  },
});
