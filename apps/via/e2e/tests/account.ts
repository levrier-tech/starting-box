import { expect, type BrowserContext, type Page } from "@playwright/test";
import { SERVER } from "../playwright.config.ts";

/** A passkey without hardware: Chrome's virtual authenticator. */
export async function virtualAuthenticator(context: BrowserContext, page: Page) {
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable", { enableUI: false });
  await cdp.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
}

/**
 * Does `action` until `check` passes. The server limits how fast its pages
 * may write: refused, a page says so and stays, and a person would press
 * again a little later.
 */
export async function untilItTakes(
  action: () => Promise<unknown>,
  check: () => Promise<unknown>,
) {
  await expect(async () => {
    await action();
    await check();
  }).toPass({ timeout: 40_000, intervals: [3500] });
}

/** A new account on the server, signed in, with the three identities its
 * onboarding proposes. */
export async function createAccount(page: Page) {
  await page.goto(`${SERVER}/signup/`);
  await untilItTakes(
    () =>
      page
        .getByRole("button", { name: "Create my account" })
        .click({ timeout: 2000 }),
    () => expect(page).toHaveURL(/\/welcome\//, { timeout: 4000 }),
  );
  // The page creates the recovery code by itself, which takes a moment.
  // Refused for going too fast, it offers a button, or shows nothing: a
  // person would press the button, or load the page again. Loaded again
  // once the code exists, the page offers a new one instead.
  const kept = page.getByLabel("I kept my recovery code");
  const button = (name: string) => page.getByRole("button", { name });
  await expect(async () => {
    try {
      await expect(kept).toBeVisible({ timeout: 5000 });
      return;
    } catch {
      // Not there yet: do what the page offers.
    }
    if (await button("Create a recovery code").isVisible()) {
      await button("Create a recovery code").click({ timeout: 2000 });
    } else if (await button("Create a new code").isVisible()) {
      await button("Create a new code").click({ timeout: 2000 });
      await button("Replace it").click({ timeout: 2000 });
    } else {
      await page.reload();
    }
    await expect(kept).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 60_000 });
  await kept.check();
  await untilItTakes(
    () =>
      button("Continue to my identities").click({ timeout: 2000 }),
    () => expect(page).toHaveURL(/\/identities\/$/, { timeout: 4000 }),
  );
  await expect(page.locator(".identity-name")).toHaveText([
    "Public",
    "Personal",
    "Work",
  ]);
}
