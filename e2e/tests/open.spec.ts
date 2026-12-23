import { expect, test } from "@playwright/test";

import { addPasskeyDevice, seal, setupToken, visitor, watch } from "./helpers";

test.use({ baseURL: process.env.ESCROW_E2E_OPEN_URL });

test("anyone can join an open site, once it is set up", async ({ browser, page, baseURL }) => {
  await addPasskeyDevice(page);
  await page.goto("/");
  await page.getByLabel("Setup code").fill(await setupToken(process.env.ESCROW_E2E_OPEN_DIR));
  await page.getByRole("button", { name: "Create my account" }).click();
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();

  const stranger = await visitor(browser);
  const problems = watch(stranger);
  await addPasskeyDevice(stranger);
  await stranger.goto(`${baseURL}/`);
  await stranger.getByRole("link", { name: "Sign in" }).click();
  await stranger.getByRole("radio", { name: "Create an account" }).check({ force: true });
  await stranger.getByRole("button", { name: "Create my account" }).click();
  await expect(stranger.getByText("You haven't sealed anything yet")).toBeVisible();
  await seal(stranger, { title: "Mine", text: "hello" });

  // Accounts can't see each other's seals.
  await page.reload();
  await expect(page.getByText("You haven't sealed anything yet")).toBeVisible();
  expect(problems).toEqual([]);
});
