// Starts a new, empty server for the tests, and clears up after it.

import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const port = process.env.ESCROW_E2E_PORT;
const dir = process.env.ESCROW_E2E_DIR;
const provider = process.env.ESCROW_E2E_IDP_PORT;
const server = process.env.ESCROW_E2E_SERVER ?? path.join(root, "target/debug/escrow");

if (!port || !dir || !path.basename(dir).startsWith("escrow-e2e-")) {
  throw new Error("Run this through Playwright, which says where to put the server's files.");
}
if (!fs.existsSync(server)) {
  throw new Error(`There is no server at ${server}. Run "cargo build" first.`);
}

fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(dir, { mode: 0o700 });
const config = path.join(dir, "config.toml");
fs.writeFileSync(
  config,
  `[server]\nlisten = "127.0.0.1:${port}"\nbase_url = "http://localhost:${port}"\n` +
    `[accounts]\nsign_ups = "${process.env.ESCROW_E2E_SIGN_UPS ?? "invite"}"\n` +
    (provider
      ? `[oidc]\nname = "Example"\nendpoint = "http://localhost:${provider}"\n` +
        `client_id = "escrow"\nclient_secret = "secret"\n`
      : ""),
);

const child = spawn(server, ["serve", "--config", config], { cwd: dir, stdio: "inherit" });
for (const signal of ["SIGTERM", "SIGINT"]) {
  process.on(signal, () => child.kill("SIGTERM"));
}
child.on("exit", (code) => {
  fs.rmSync(dir, { recursive: true, force: true });
  process.exit(code ?? 1);
});
