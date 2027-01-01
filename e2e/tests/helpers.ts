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
  await page.getByRole("button", { name: "Account menu" }).click();
  await page.getByRole("menuitem", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: "Account menu" })).toHaveCount(0);
}

export async function read(download: Download): Promise<Buffer> {
  return fs.readFile(await download.path());
}

/** Types into "Seal something" and seals it with Escrow, giving back the link to share. */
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
  await page.getByRole("link", { name: "New seal" }).click();
  if (file) {
    await page.getByRole("radio", { name: "Choose a file" }).check({ force: true });
    await page.locator("input[type=file]").setInputFiles(file);
  } else {
    await write(page, text ?? "");
  }
  await page.getByLabel("Title").fill(title);
  if (guessable) await turn(page, "Prevent guessing", false);
  if (mine) await turn(page, "Keep the original here too", false);
  return finish(page);
}

export async function write(page: Page, text: string): Promise<void> {
  await page.getByLabel("What do you want to seal?").fill(text);
}

/** Flips a switch that is the other way at the moment. */
export async function turn(page: Page, name: string, on: boolean): Promise<void> {
  const choice = page.getByRole("switch", { name });
  await expect(choice).toBeChecked({ checked: !on });
  await choice.setChecked(on, { force: true });
}

/** Seals what is on the page, giving back the link to share. */
export async function finish(page: Page): Promise<string> {
  await expect(page.locator(".words")).toBeVisible();
  await page.getByRole("button", { name: "Seal it" }).click();
  await expect(page.getByRole("heading", { name: "It's sealed" })).toBeVisible();
  return (await page.locator(".message b").innerText()).trim();
}

/** The author's own page for the seal that `link` is about. */
export function ownPage(link: string): string {
  return `/seals/${wordsIn(link)}`;
}

export function wordsIn(link: string): string {
  return new URL(link).pathname.split("/")[2];
}

export async function openSeal(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Open the seal…" }).click();
  const dialog = page.getByRole("alertdialog", { name: "Open the seal?" });
  // They have to say that they know it is for good.
  await dialog.getByRole("button", { name: "Show everyone" }).click();
  await expect(dialog.getByText("Tick this box first.")).toBeVisible();
  await dialog.getByLabel("I understand I can't close it again").check({ force: true });
}
