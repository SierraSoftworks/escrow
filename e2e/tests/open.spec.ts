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

  for (const [name, third] of [
    ["How it works", "Wait"],
    ["Why guessing matters", "Grow"],
  ]) {
    await page.emulateMedia({ reducedMotion: null });
    const loop = page.getByRole("region", { name });
    const caption = loop.getByRole("listitem");
    const moving = () =>
      loop.evaluate(
        (all) => all.getAnimations({ subtree: true }).filter((one) => one.playState === "running").length,
      );
    await loop.scrollIntoViewIfNeeded();
    await loop.getByRole("button", { name: "Check", exact: true }).click();
    await expect(caption.nth(3)).toHaveCSS("opacity", "1");
    await expect(caption.nth(0)).toHaveCSS("opacity", "0");

    await loop.getByRole("button", { name: "Pause" }).click();
    await loop.getByRole("button", { name: third, exact: true }).click();
    await expect.poll(moving).toBe(0);
    await expect(caption.nth(2)).toHaveCSS("opacity", "1");
    await loop.getByRole("button", { name: "Play" }).click();
    await expect.poll(moving).toBeGreaterThan(0);

    // It never moves for people who don't want that, but they can still look at each stage.
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.reload();
    await expect.poll(moving).toBe(0);
    await expect(loop.getByRole("button", { name: "Pause" })).toHaveCount(0);
    await expect(caption.nth(0)).toHaveCSS("opacity", "1");
    for (const [i, button] of (await loop.getByRole("button").all()).entries()) {
      await button.click();
      await expect(caption.nth(i)).toHaveCSS("opacity", "1");
    }
  }

  // Everything fits on a phone.
  await page.setViewportSize({ width: 360, height: 740 });
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(360);
  expect(problems).toEqual([]);
});
