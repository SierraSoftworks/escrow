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

test("the welcome page shows how it works, and can be stopped", async ({ browser, baseURL }) => {
  const page = await visitor(browser);
  const problems = watch(page);
  await page.goto(`${baseURL}/`);
  const demo = page.getByRole("region", { name: "How it works" });
  const caption = demo.getByRole("listitem");
  await expect(caption.nth(0)).toHaveCSS("opacity", "1");
  await expect(caption.nth(1)).toHaveCSS("opacity", "0");
  await demo.getByRole("button", { name: "Open", exact: true }).click();
  await expect(caption.nth(2)).toHaveCSS("opacity", "1");
  await expect(caption.nth(0)).toHaveCSS("opacity", "0");

  await demo.getByRole("button", { name: "Pause" }).click();
  await demo.getByRole("button", { name: "Share", exact: true }).click();
  const moving = () =>
    demo.evaluate(
      (all) => all.getAnimations({ subtree: true }).filter((one) => one.playState === "running").length,
    );
  await expect.poll(moving).toBe(0);
  await expect(caption.nth(1)).toHaveCSS("opacity", "1");
  await demo.getByRole("button", { name: "Play" }).click();
  await expect.poll(moving).toBeGreaterThan(0);

  // It never moves for people who don't want that, but they can still look at each stage.
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.reload();
  await expect.poll(moving).toBe(0);
  await expect(demo.getByRole("button", { name: "Pause" })).toHaveCount(0);
  await expect(caption.nth(1)).toHaveCSS("opacity", "1");
  await demo.getByRole("button", { name: "Open", exact: true }).click();
  await expect(caption.nth(2)).toHaveCSS("opacity", "1");
  expect(problems).toEqual([]);
});
