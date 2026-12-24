import { expect, test, type Page } from "@playwright/test";

import { addPasskeyDevice, setupToken, signOut, visitor, watch } from "./helpers";

test.use({ baseURL: process.env.ESCROW_E2E_SSO_URL });
test.describe.configure({ mode: "serial" });

/** Chooses who to be at the identity provider. */
async function be(page: Page, name: string): Promise<void> {
  await page.getByRole("link", { name, exact: true }).click();
}

test("a passkey account can be linked to single sign-on", async ({ page }) => {
  const problems = watch(page);
  await addPasskeyDevice(page);
  await page.goto("/");
  await page.getByLabel("Setup code").fill(await setupToken(process.env.ESCROW_E2E_SSO_DIR));
  await page.getByRole("button", { name: "Create my account" }).click();
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();

  await page.getByRole("button", { name: "Account menu" }).click();
  await page.getByRole("menuitem", { name: "Your account" }).click();
  await expect(page.getByText("Add a second way in")).toBeVisible();
  await page.getByRole("button", { name: "Connect Example" }).click();
  await be(page, "Ada");
  await expect(page.getByRole("heading", { name: "Ways to sign in" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Example" })).toBeVisible();
  await expect(page.getByText("Add a second way in")).toHaveCount(0);
  // Nothing from the provider stays in the address.
  expect(new URL(page.url()).pathname).toBe("/account");
  expect(new URL(page.url()).search).toBe("");

  // Asking for a private page asks for a sign-in, and then carries on to it.
  await signOut(page);
  await page.goto("/account");
  await page.getByRole("button", { name: "Use Example" }).click();
  await be(page, "Ada");
  await expect(page.getByRole("heading", { name: "Passkey 1" })).toBeVisible();
  expect(problems).toEqual([]);
});

test("a single sign-on account can gain a passkey", async ({ browser, baseURL }) => {
  const page = await visitor(browser);
  const problems = watch(page);
  await addPasskeyDevice(page);

  await page.goto(`${baseURL}/sign-in`);
  await page.getByRole("button", { name: "Use Example" }).click();
  await be(page, "Cancel");
  await expect(page.getByRole("alert")).toContainText("You didn't finish");
  await page.getByRole("button", { name: "Go back" }).click();

  // Signing in never makes an account by surprise.
  await page.getByRole("button", { name: "Use Example" }).click();
  await be(page, "Grace");
  await expect(page.getByRole("alert")).toContainText("No account here uses");
  await page.getByRole("button", { name: "Create my account with Example" }).click();
  await be(page, "Grace");
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();

  await page.goto(`${baseURL}/account`);
  await expect(page.getByText("You can only sign in with Example")).toBeVisible();
  await expect(page.getByRole("button", { name: "Remove…" })).toHaveCount(0);
  await page.getByRole("button", { name: "Add a passkey" }).click();
  await expect(page.getByRole("heading", { name: "Passkey 1" })).toBeVisible();

  await signOut(page);
  await page.goto(`${baseURL}/account`);
  await page.getByRole("button", { name: "Use face, fingerprint or PIN" }).click();
  await page.getByRole("button", { name: "Remove…" }).last().click();
  await page.getByRole("button", { name: "Remove it" }).click();
  await expect(page.getByText("Add a second way in")).toBeVisible();
  await expect(page.getByRole("button", { name: "Connect Example" })).toBeVisible();
  expect(problems).toEqual([]);
});

test("signing in in another tab keeps what was being sealed", async ({ browser, baseURL }) => {
  const page = await visitor(browser);
  await page.goto(`${baseURL}/new`);
  await page.getByLabel("Your text").fill("Still here");
  await page.getByRole("button", { name: /^You keep the original and the key/ }).click();
  const [tab] = await Promise.all([
    page.context().waitForEvent("page"),
    page.getByRole("link", { name: /Use Example in a new tab/ }).click(),
  ]);
  await tab.getByRole("button", { name: "Use Example" }).click();
  await be(tab, "Ada");
  await expect(tab.getByRole("button", { name: "Account menu" })).toBeVisible();
  await tab.close();
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  // They may still want to keep it themselves, so nothing is chosen for them.
  await expect(page.getByRole("radio", { name: /Escrow keeps it safe/ })).toBeEnabled();
  await expect(page.getByRole("radio", { name: "I'll keep it and the key" })).toBeChecked();
  await expect(page.getByLabel("Your text")).toHaveValue("Still here");
});

test("an invite can be used with single sign-on", async ({ browser, baseURL }) => {
  const page = await visitor(browser);
  await page.goto(`${baseURL}/sign-in`);
  await page.getByRole("button", { name: "Use Example" }).click();
  await be(page, "Ada");
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();
  await page.goto(`${baseURL}/account`);
  await page.getByRole("button", { name: "Make an invite" }).click();
  const link = await page.getByLabel("Invite link").inputValue();

  const guest = await visitor(browser);
  await guest.goto(link);
  await guest.getByRole("button", { name: "Create it with Example" }).click();
  // Changing their mind doesn't lose the invite.
  await be(guest, "Cancel");
  await guest.getByRole("button", { name: "Go back" }).click();
  await guest.getByRole("button", { name: "Create it with Example" }).click();
  await be(guest, "Grace");
  await expect(guest.getByText("You haven't sealed anything yet")).toBeVisible();
  expect(new URL(guest.url()).hash).toBe("");
  await page.reload();
  await expect(page.getByText("Used", { exact: true })).toBeVisible();
});
