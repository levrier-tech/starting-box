import { defineConfig, devices } from "@playwright/test";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

// The suite signs in for real: a brig·id server (seedling, as it is
// released), a passkey from a virtual authenticator, and via.
//
//   SEEDLING   the executable of the server   (`seedling`, on the PATH)
//   VIA        the executable of via          (../target/debug/via)
export const SEEDLING = process.env.SEEDLING ?? "seedling";
export const VIA_PROGRAM =
  process.env.VIA ?? path.resolve(here, "../target/debug/via");

// Two sites in the browser's sense (a name and an address): the server's
// session cookie is not sent when via sends someone there. Both are
// reachable from via itself, which asks the server for its keys.
export const SERVER = "http://localhost:8080";
export const VIA = "http://127.0.0.1:8090";

// One directory, one database and one master key per run. They are kept in
// the environment so that the workers, which read this file again, and the
// commands typed on the server's database all name the same.
process.env.E2E_DIR ??= fs.mkdtempSync(path.join(os.tmpdir(), "via-e2e-"));
process.env.E2E_MASTER_KEY ??= randomBytes(32).toString("hex");
export const DIR = process.env.E2E_DIR;

/** What the server is started with, and what its commands read. */
export const serverEnv: Record<string, string> = {
  BRIGID_MASTER_KEY: process.env.E2E_MASTER_KEY,
  BRIGID_SERVER__DOMAIN: "localhost",
  BRIGID_SERVER__HOST: "127.0.0.1",
  BRIGID_SERVER__PORT: "8080",
  BRIGID_SERVER__PUBLIC_URL: SERVER,
  BRIGID_DATABASE__PATH: path.join(DIR, "brigid.db"),
};

export default defineConfig({
  testDir: "./tests",
  // The server limits how fast pages may write, and a person who is told
  // "later" tries again: so do the tests, which takes time.
  timeout: 120_000,
  fullyParallel: false,
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["github"], ["list"]] : "list",
  globalSetup: "./tests/global-setup.ts",
  // via answers in the language the browser asks for.
  use: { baseURL: VIA, locale: "en-GB", screenshot: "only-on-failure" },
  // A passkey needs a virtual authenticator, which Playwright only has for
  // Chromium.
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: [
    {
      command: SEEDLING,
      port: 8080,
      reuseExistingServer: false,
      timeout: 60_000,
      env: serverEnv,
    },
  ],
});
