import { execFileSync } from "node:child_process";
import { SEEDLING, serverEnv } from "../playwright.config.ts";

/** `seedling …` on the database of the running server, the way its operator
 * types it on the machine. Returns what it prints. */
export function seedling(...args: string[]): string {
  return execFileSync(SEEDLING, args, {
    encoding: "utf8",
    // What the command says on error is read by the caller, not printed.
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, ...serverEnv },
  });
}

/** Whether `err` is the server saying it has no command `name`: one older
 * than the command. */
export function hasNoCommand(err: unknown, name: string): boolean {
  const stderr = String((err as { stderr?: unknown }).stderr ?? "");
  return stderr.includes(`unrecognized subcommand '${name}'`);
}

/**
 * Whether this server can show a service several identities of a person
 * together. One that cannot shows via one identity at a time, which via
 * handles too: what needs several says so and does not run.
 */
export const showsSeveralIdentities = () =>
  process.env.E2E_SEVERAL_IDENTITIES === "yes";

/** Whether the server lets via see several identities of a person together. */
export function grantMultiIdentity(granted: boolean) {
  const clientId = process.env.E2E_CLIENT_ID;
  if (!clientId) throw new Error("via is not registered on the server");
  seedling("client", "multi-identity", clientId, granted ? "on" : "off");
}
