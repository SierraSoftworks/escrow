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

  await page.getByRole("button", { name: /Your account/ }).click();
  await page.getByRole("menuitem", { name: "Ways to sign in" }).click();
  await expect(page.getByText("You have only one passkey")).toBeVisible();
  await page.getByRole("button", { name: "Add Example" }).click();
  await be(page, "Ada");
  await expect(page.getByRole("heading", { name: "Example" })).toBeVisible();
  await expect(page.getByText("You have only one passkey")).toHaveCount(0);
  // Nothing from the provider stays in the address.
  expect(new URL(page.url()).pathname).toBe("/passkeys");
  expect(new URL(page.url()).search).toBe("");

  // Asking for a private page asks for a sign-in, and then carries on to it.
  await signOut(page);
  await page.goto("/new");
  await page.getByRole("button", { name: "Sign in with Example" }).click();
  await be(page, "Ada");
  await expect(page.getByRole("heading", { name: "Seal something" })).toBeVisible();
  await page.goto("/passkeys");
  await expect(page.getByRole("heading", { name: "Passkey 1" })).toBeVisible();
  expect(problems).toEqual([]);
});

test("a single sign-on account can gain a passkey", async ({ browser, baseURL }) => {
  const page = await visitor(browser);
  const problems = watch(page);
  await addPasskeyDevice(page);

  await page.goto(`${baseURL}/sign-in`);
  await page.getByRole("button", { name: "Sign in with Example" }).click();
  await be(page, "Cancel");
  await expect(page.getByRole("alert")).toContainText("You didn't finish");
  await page.getByRole("button", { name: "Go back" }).click();

  // Signing in never makes an account by surprise.
  await page.getByRole("button", { name: "Sign in with Example" }).click();
  await be(page, "Grace");
  await expect(page.getByRole("alert")).toContainText("No account here uses");
  await page.getByRole("button", { name: "Create my account with Example" }).click();
  await be(page, "Grace");
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();

  await page.goto(`${baseURL}/passkeys`);
  await expect(page.getByText("You can only sign in with Example")).toBeVisible();
  await expect(page.getByRole("button", { name: "Remove…" })).toHaveCount(0);
  await page.getByRole("button", { name: "Add a passkey" }).click();
  await expect(page.getByRole("heading", { name: "Passkey 1" })).toBeVisible();

  await signOut(page);
  await page.goto(`${baseURL}/passkeys`);
  await page.getByRole("button", { name: /Sign in with face/ }).click();
  await page.getByRole("button", { name: "Remove…" }).last().click();
  await page.getByRole("button", { name: "Remove it" }).click();
  await expect(page.getByText("You have only one passkey")).toBeVisible();
  await expect(page.getByRole("button", { name: "Add Example" })).toBeVisible();
  expect(problems).toEqual([]);
});

test("an invite can be used with single sign-on", async ({ browser, baseURL }) => {
  const page = await visitor(browser);
  await page.goto(`${baseURL}/sign-in`);
  await page.getByRole("button", { name: "Sign in with Example" }).click();
  await be(page, "Ada");
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();
  await page.goto(`${baseURL}/invites`);
  await page.getByRole("button", { name: "Make an invite" }).click();
  const link = await page.locator(".message b").innerText();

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
  await expect(page.getByText(/^Used\./)).toBeVisible();
});
