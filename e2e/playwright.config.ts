import os from "node:os";
import path from "node:path";

import { defineConfig, devices } from "@playwright/test";

// Not Escrow's own port, so that this never touches a server somebody is really using.
const port = Number(process.env.ESCROW_E2E_PORT ?? 18932);
// Passkeys belong to a name, so an IP address won't do.
const baseURL = `http://localhost:${port}`;

// The tests read the setup token that the server leaves in here.
process.env.ESCROW_E2E_DIR ??= path.join(os.tmpdir(), `escrow-e2e-${port}`);

export default defineConfig({
  testDir: "./tests",
  // One server and one account, which the first test makes.
  workers: 1,
  forbidOnly: !!process.env.CI,
  timeout: 30_000,
  expect: { timeout: 10_000 },
  reporter: [["list"]],
  use: {
    ...devices["Desktop Chrome"],
    baseURL,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    permissions: ["clipboard-read", "clipboard-write"],
    // For a machine that already has a Chromium and shouldn't download another.
    launchOptions: { executablePath: process.env.ESCROW_E2E_CHROMIUM || undefined },
  },
  webServer: {
    command: "node scripts/start-server.mjs",
    url: `${baseURL}/robots.txt`,
    reuseExistingServer: false,
    timeout: 30_000,
    stdout: "ignore",
    stderr: "pipe",
    gracefulShutdown: { signal: "SIGTERM", timeout: 15_000 },
    env: { ESCROW_E2E_PORT: String(port), ESCROW_E2E_DIR: process.env.ESCROW_E2E_DIR },
  },
});
