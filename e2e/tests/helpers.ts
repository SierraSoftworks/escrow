import fs from "node:fs/promises";
import path from "node:path";

import { expect, type Browser, type Download, type Page } from "@playwright/test";

/** Gives the page a passkey device that says yes to everything. */
export async function addPasskeyDevice(
  page: Page,
  transport: "internal" | "usb" = "internal",
): Promise<void> {
  const client = await page.context().newCDPSession(page);
  await client.send("WebAuthn.enable", { enableUI: false });
  await client.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport,
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
}

/** Fails the test if the page breaks its own security policy or the app crashes. */
export function watch(page: Page): string[] {
  const problems: string[] = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  page.on("console", (message) => {
    // The browser also reports ordinary refusals, such as asking who is signed in.
    if (message.type() === "error" && !message.text().includes("Failed to load resource")) {
      problems.push(message.text());
    }
  });
  return problems;
}

export function setupToken(dir = process.env.ESCROW_E2E_DIR): Promise<string> {
  if (!dir) throw new Error("ESCROW_E2E_DIR is set by playwright.config.ts");
  return fs.readFile(path.join(dir, "data", "setup-token"), "utf8");
}

export async function visitor(browser: Browser): Promise<Page> {
  const context = await browser.newContext();
  return context.newPage();
}

export async function signOut(page: Page): Promise<void> {
  await page.getByRole("button", { name: /Your account/ }).click();
  await page.getByRole("menuitem", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: /Your account/ })).toHaveCount(0);
}

export async function read(download: Download): Promise<Buffer> {
  return fs.readFile(await download.path());
}

/** Types into "Seal something" and seals it, giving back the short link. */
export async function seal(
  page: Page,
  {
    title,
    text,
    file,
    mine,
    guessable,
  }: { title: string; text?: string; file?: string; mine?: boolean; guessable?: boolean },
): Promise<string> {
  await page.getByRole("link", { name: "New", exact: true }).click();
  if (file) {
    await page.getByRole("radio", { name: "File", exact: true }).check({ force: true });
    await page.locator("input[type=file]").setInputFiles(file);
  } else {
    await page.getByLabel("Your text").fill(text ?? "");
  }
  await page.getByLabel("Title").fill(title);
  const prevent = page.getByRole("switch", { name: /Prevent guessing/ });
  await expect(prevent).toBeChecked();
  if (guessable) await prevent.uncheck({ force: true });
  if (mine) await page.getByRole("radio", { name: "I'll keep it myself" }).check({ force: true });
  await expect(page.locator(".words")).not.toHaveClass(/words--empty/);
  await page.getByRole("button", { name: "Seal it" }).click();
  await expect(page.getByRole("heading", { name: "It's sealed" })).toBeVisible();
  return (await page.locator(".message b").innerText()).trim();
}

export async function openSeal(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Open the seal…" }).click();
  const dialog = page.getByRole("alertdialog", { name: "Open the seal?" });
  await expect(dialog.getByRole("button", { name: "Show everyone" })).toBeDisabled();
  await dialog.getByLabel("I understand I can't close it again").check({ force: true });
}
