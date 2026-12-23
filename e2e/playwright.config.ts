import os from "node:os";
import path from "node:path";

import { defineConfig, devices } from "@playwright/test";

// Not Escrow's own port, so that this never touches a server somebody is really using.
const port = Number(process.env.ESCROW_E2E_PORT ?? 18932);
// Passkeys belong to a name, so an IP address won't do.
const baseURL = `http://localhost:${port}`;

// The tests read the setup token that the server leaves in here.
process.env.ESCROW_E2E_DIR ??= path.join(os.tmpdir(), `escrow-e2e-${port}`);

// A second server, which lets anybody join.
process.env.ESCROW_E2E_OPEN_URL = `http://localhost:${port + 1}`;
process.env.ESCROW_E2E_OPEN_DIR = `${process.env.ESCROW_E2E_DIR}-open`;

// A third, where people can also sign in with an identity provider, which is the fourth.
process.env.ESCROW_E2E_SSO_URL = `http://localhost:${port + 2}`;
process.env.ESCROW_E2E_SSO_DIR = `${process.env.ESCROW_E2E_DIR}-sso`;
const provider = String(port + 3);

function server(port: number, dir: string, signUps: string, extra = {}) {
  return {
    command: "node scripts/start-server.mjs",
    url: `http://localhost:${port}/robots.txt`,
    reuseExistingServer: false,
    timeout: 30_000,
    stdout: "ignore" as const,
    stderr: "pipe" as const,
    gracefulShutdown: { signal: "SIGTERM" as const, timeout: 15_000 },
    env: { ESCROW_E2E_PORT: String(port), ESCROW_E2E_DIR: dir, ESCROW_E2E_SIGN_UPS: signUps, ...extra },
  };
}

export default defineConfig({
  testDir: "./tests",
  // The tests in each file share an account, which the first one makes.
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
  webServer: [
    server(port, process.env.ESCROW_E2E_DIR, "invite"),
    server(port + 1, process.env.ESCROW_E2E_OPEN_DIR, "open"),
    server(port + 2, process.env.ESCROW_E2E_SSO_DIR, "open", { ESCROW_E2E_IDP_PORT: provider }),
    {
      command: "node scripts/identity-provider.mjs",
      url: `http://localhost:${provider}/keys`,
      reuseExistingServer: false,
      env: { ESCROW_E2E_IDP_PORT: provider },
    },
  ],
});
