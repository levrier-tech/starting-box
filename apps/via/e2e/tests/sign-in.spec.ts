import { expect, test, type Page } from "@playwright/test";
import { SERVER, VIA } from "../playwright.config.ts";
import { createAccount, untilItTakes, virtualAuthenticator } from "./account.ts";
import { grantMultiIdentity, showsSeveralIdentities } from "./server.ts";

const onTheServer = new RegExp(`^${SERVER}/continue/`);
const backOnVia = new RegExp(`^${VIA}/`);

/** From via's first page to the server's, where the person decides. */
async function startSigningIn(page: Page) {
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Sign in to Lévrier" }),
  ).toBeVisible();
  await page.getByRole("link", { name: "Sign in with brig·id" }).click();
  await expect(page).toHaveURL(onTheServer);
  await expect(
    page.getByRole("heading", { name: /Continue to Lévrier/ }),
  ).toBeVisible();
}

/** Presses the server's button that sends the person back to via. */
async function goBackWith(page: Page, button: string | RegExp) {
  await untilItTakes(
    () => page.getByRole("button", { name: button }).click({ timeout: 2000 }),
    () => expect(page).toHaveURL(backOnVia, { timeout: 3000 }),
  );
}

const names = (page: Page) => page.locator(".identity__name");

// The server limits how often an address may start a ceremony: a person
// does not create three accounts in ten seconds either.
test.beforeEach(async ({ page }) => {
  await page.waitForTimeout(4000);
});

test("someone shows two of their identities, and via lists those two", async ({
  page,
  context,
}) => {
  test.skip(
    !showsSeveralIdentities(),
    "this server cannot show a service several identities",
  );
  await virtualAuthenticator(context, page);
  await createAccount(page);

  // The server asks which identities via may see together, and ticks none
  // for the person.
  await startSigningIn(page);
  await expect(page.getByRole("checkbox")).toHaveCount(3);
  await expect(page.getByRole("checkbox", { checked: true })).toHaveCount(0);
  await page.getByRole("checkbox", { name: "Personal" }).check();
  await page.getByRole("checkbox", { name: "Work" }).check();
  await page.getByRole("button", { name: "Continue", exact: true }).click();
  await expect(
    page.getByText(/will know that .* are the same person/),
  ).toBeVisible();
  await goBackWith(page, "Continue with 2 identities");

  // The two ticked, by their names, and not the third.
  await expect(page).toHaveURL(`${VIA}/`);
  await expect(
    page.getByRole("heading", { name: "Your identities" }),
  ).toBeVisible();
  await expect(names(page)).toHaveText(["Personal", "Work"]);
  await expect(page.locator("main")).not.toContainText("Public");

  // Still signed in on the next visit.
  await page.reload();
  await expect(names(page)).toHaveText(["Personal", "Work"]);

  // Signing out is via's own business: the list is gone, here and now.
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(
    page.getByRole("heading", { name: "Sign in to Lévrier" }),
  ).toBeVisible();
  await page.goto("/");
  await expect(
    page.getByRole("link", { name: "Sign in with brig·id" }),
  ).toBeVisible();
});

test("someone who goes back without signing in shows nothing", async ({
  page,
  context,
}) => {
  await virtualAuthenticator(context, page);
  await createAccount(page);

  await startSigningIn(page);
  await goBackWith(page, /Cancel and go back to/);
  await expect(
    page.getByRole("heading", { name: "Sign-in did not complete" }),
  ).toBeVisible();
  await expect(page.locator("main")).toContainText(
    "The sign-in was cancelled. Nothing was shared.",
  );

  // And via knows nobody.
  await page.getByRole("link", { name: "Try again" }).click();
  await expect(page).toHaveURL(onTheServer);
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Sign in to Lévrier" }),
  ).toBeVisible();
});

test("a server that keeps identities apart shows one, without its name", async ({
  page,
  context,
}) => {
  await virtualAuthenticator(context, page);
  await createAccount(page);

  const several = showsSeveralIdentities();
  if (several) grantMultiIdentity(false);
  try {
    // One identity is chosen, and none for the person.
    await startSigningIn(page);
    await expect(page.getByRole("checkbox")).toHaveCount(0);
    await expect(page.getByRole("radio")).toHaveCount(3);
    await expect(page.getByRole("radio", { checked: true })).toHaveCount(0);
    await page.getByRole("radio", { name: "Personal" }).click();
    await goBackWith(page, "Continue with Personal");

    await expect(
      page.getByRole("heading", { name: "Your identities" }),
    ).toBeVisible();
    await expect(page.locator("main")).toContainText(
      "Your brig·id server shows Lévrier one identity at a time, without its name.",
    );
    await expect(names(page)).toHaveText(["Identity"]);
    await expect(page.locator("main")).not.toContainText("Personal");
  } finally {
    if (several) grantMultiIdentity(true);
  }
});
