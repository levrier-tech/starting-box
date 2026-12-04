/**
 * Once the server runs: opens it to new accounts (a new server takes them by
 * invitation, and the suite creates its own), registers via on it the way its
 * operator does on the machine and, on a server that can, lets via see
 * several identities of a person, then starts via with what was printed.
 */
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { DIR, SERVER, VIA, VIA_PROGRAM } from "../playwright.config.ts";
import { grantMultiIdentity, hasNoCommand, seedling } from "./server.ts";

/**
 * The suite creates several accounts from one address, more than a server
 * allows a day by default. A server too old to have the setting has no such
 * limit, and nothing is changed.
 */
function allowManySignUps() {
  try {
    seedling("limits", "set", "sign_ups_per_ip_per_day", "1000");
  } catch (err) {
    if (!hasNoCommand(err, "limits")) throw err;
  }
}

/** Lets the server grant services several identities, when it can at all. */
function allowSeveralIdentities(): boolean {
  try {
    seedling("multi-identity", "all");
    return true;
  } catch (err) {
    if (!hasNoCommand(err, "multi-identity")) throw err;
    return false;
  }
}

/** `client_id=…` and `client_secret=…`, as `seedling client add` prints them. */
function register(): Record<string, string> {
  const printed = seedling(
    "client",
    "add",
    "--name",
    "Lévrier",
    "--redirect-uri",
    `${VIA}/callback`,
  );
  return Object.fromEntries(
    printed
      .split("\n")
      .filter((line) => /^[a-z_]+=/.test(line))
      .map((line) => line.split(/=(.*)/s).slice(0, 2) as [string, string]),
  );
}

async function answers(url: string): Promise<boolean> {
  try {
    return (await fetch(url)).ok;
  } catch {
    return false;
  }
}

export default async function setup() {
  seedling("signup", "open");
  allowManySignUps();
  const several = allowSeveralIdentities();
  process.env.E2E_SEVERAL_IDENTITIES = several ? "yes" : "no";
  const registered = register();
  if (!registered.client_id || !registered.client_secret) {
    throw new Error("the server did not print the registration of via");
  }
  process.env.E2E_CLIENT_ID = registered.client_id;
  if (several) grantMultiIdentity(true);

  const secret = path.join(DIR, "client-secret");
  fs.writeFileSync(secret, registered.client_secret, { mode: 0o600 });
  const data = path.join(DIR, "via");
  fs.mkdirSync(data);
  const via = spawn(VIA_PROGRAM, [], {
    stdio: "inherit",
    env: {
      ...process.env,
      VIA_LISTEN: new URL(VIA).host,
      VIA_PUBLIC_URL: VIA,
      VIA_ISSUER: SERVER,
      VIA_DATA_DIR: data,
      VIA_CLIENT_ID: registered.client_id,
      VIA_CLIENT_SECRET_FILE: secret,
    },
  });
  let stopped: number | null | undefined;
  via.once("exit", (code) => {
    stopped = code;
  });
  for (let waited = 0; !(await answers(`${VIA}/healthz`)); waited += 100) {
    if (stopped !== undefined || waited > 10_000) {
      via.kill();
      throw new Error(`via did not start (${stopped ?? "no answer"})`);
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  return () =>
    new Promise<void>((resolve) => {
      via.once("exit", () => resolve());
      via.kill();
    });
}
