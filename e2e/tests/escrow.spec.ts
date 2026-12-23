import { createHmac } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { addPasskeyDevice, openSeal, read, seal, setupToken, visitor, watch } from "./helpers";

// The tests share one account, so they run in order on one page.
test.describe.configure({ mode: "serial" });

let author: Page;
let problems: string[];

test.beforeAll(async ({ browser }) => {
  author = await visitor(browser);
  problems = watch(author);
  await addPasskeyDevice(author);
});

test.afterEach(() => expect(problems).toEqual([]));
test.afterAll(() => author.context().close());

test("the first person sets it up, and can sign out and in again", async () => {
  await author.goto("/");
  await expect(author.getByRole("heading", { name: "Set up Escrow" })).toBeVisible();
  await author.getByLabel("Setup code").fill("wrong");
  await author.getByRole("button", { name: "Create my account" }).click();
  await expect(author.getByRole("alert")).toBeVisible();

  await author.getByLabel("Setup code").fill(await setupToken());
  await author.getByRole("button", { name: "Create my account" }).click();
  await expect(author.getByText("You haven't sealed anything yet")).toBeVisible();

  await author.getByRole("button", { name: /Your account/ }).click();
  await author.getByRole("menuitem", { name: "Sign out" }).click();
  await expect(author.getByRole("heading", { name: "Seal it now, show it later" })).toBeVisible();

  // Asking for a private page asks for a sign-in, and then carries on to it.
  await author.goto("/new");
  await author.getByRole("button", { name: /Sign in with face/ }).click();
  await expect(author.getByRole("heading", { name: "Seal something" })).toBeVisible();
});

test("text is sealed, shared, checked and opened", async ({ browser }) => {
  const text = "Northfield will win 2-1.\nThe last goal is after the 80th minute.";
  const link = await seal(author, { title: "My prediction", text });
  expect(link).toMatch(/\/p\/[a-z]+(-[a-z]+){5}$/);

  await author.getByRole("button", { name: "Copy message" }).click();
  await expect
    .poll(() => author.evaluate(() => navigator.clipboard.readText()))
    .toBe(
      `I've sealed something and will show you later. This link proves I haven't changed it: ${link}`,
    );
  const [picture] = await Promise.all([
    author.waitForEvent("download"),
    author.getByRole("button", { name: "Save as picture" }).click(),
  ]);
  expect((await read(picture)).subarray(1, 4).toString()).toBe("PNG");
  const [key] = await Promise.all([
    author.waitForEvent("download"),
    author.getByRole("button", { name: "Save key file" }).click(),
  ]);
  const { proof, salt } = JSON.parse((await read(key)).toString());
  const hmac = createHmac("sha256", Buffer.from(salt, "hex")).update(text).digest("hex");
  expect(proof).toBe(`v1-${hmac}`);

  // What a chat app shows beside the link.
  const page = await (await author.request.get(link)).text();
  expect(page).toContain('property="og:title" content="Sealed: My prediction"');
  expect(page).not.toContain("Northfield");
  const image = page.match(/property="og:image" content="([^"]+)"/)![1];
  const preview = await author.request.get(image);
  expect(preview.headers()["content-type"]).toBe("image/png");
  expect((await preview.body()).subarray(1, 4).toString()).toBe("PNG");

  const friend = await visitor(browser);
  const friendProblems = watch(friend);
  await friend.goto(link);
  await expect(friend.getByRole("heading", { name: "My prediction" })).toBeVisible();
  await expect(friend.getByText("It hasn't been opened yet.")).toBeVisible();
  await expect(friend.getByText("Northfield")).toHaveCount(0);
  const words = await friend.locator(".words").innerText();
  expect(link).toContain(words.replaceAll(" ", "-"));

  // The original on its own isn't enough before the seal is opened, but with the key file it is.
  await friend.getByRole("link", { name: "I've been sent the original" }).click();
  await friend.getByLabel("What they gave you").fill(text);
  await expect(friend.getByText("You need the key file too")).toBeVisible();
  await friend.locator("input[type=file]").first().setInputFiles((await key.path())!);
  await expect(friend.getByText("Yes, it's the same")).toBeVisible();
  await friend.getByLabel("What they gave you").fill(`${text}\n`);
  await expect(friend.getByText("Yes, apart from spacing")).toBeVisible();
  await friend.getByLabel("What they gave you").fill(text.replace("2-1", "3-1"));
  await expect(friend.getByText("No, this is different")).toBeVisible();

  await author.getByRole("link", { name: "My seals" }).click();
  await author.getByRole("link", { name: "My prediction" }).click();
  await expect(author.getByText("Northfield will win 2-1.")).toBeVisible();
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this")).toBeVisible();

  await friend.goto(`${link}/${hmac}`);
  await expect(friend.getByText(/^This is exactly what was sealed on/)).toBeVisible();
  await expect(friend.locator(".content")).toHaveText(text);

  // Now the six words are enough, even misspelt.
  await friend.goto("/check");
  await friend.getByLabel("Link or six words").fill(words.replace(/^(\w{4,})/, "$1x").toUpperCase());
  await friend.getByLabel("What they gave you").fill(text);
  await expect(friend.getByText("Yes, it's the same")).toBeVisible();

  await author.getByRole("button", { name: "Delete the original…" }).click();
  await author.getByRole("button", { name: "Delete the original", exact: true }).click();
  await expect(author.getByText("Escrow has deleted what it had.")).toBeVisible();
  await friend.goto(link);
  await expect(friend.getByText(/^Opened, and then deleted on/)).toBeVisible();
  await expect(friend.getByText("Northfield")).toHaveCount(0);
  expect(friendProblems).toEqual([]);
  await friend.context().close();
});

test("a site that shows something else is caught", async ({ browser }) => {
  const link = await seal(author, { title: "Tampering", text: "the truth" });
  await author.goto(link.replace("/p/", "/seals/"));
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this")).toBeVisible();

  const friend = await visitor(browser);
  await friend.route("**/content", (route) => route.fulfill({ body: "a lie" }));
  await friend.goto(link);
  await expect(friend.getByText("This isn't what was sealed")).toBeVisible();
  await expect(friend.getByText("a lie")).toHaveCount(0);

  // A link with the whole proof in it isn't fooled by another seal with the same words.
  await friend.goto(`${link}/${"0".repeat(64)}`);
  await expect(friend.getByText("This link is damaged")).toBeVisible();
  await friend.context().close();
});

test("a file is sealed, and saved again exactly as it was", async ({ browser }, info) => {
  const file = path.join(info.outputDir, "photo of plans.png");
  // A real one-pixel picture, with enough after it to need several pieces.
  const png = Buffer.concat([
    Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
      "base64",
    ),
    Buffer.alloc(9 * 1024 * 1024, 7),
  ]);
  await fs.mkdir(info.outputDir, { recursive: true });
  await fs.writeFile(file, png);

  const link = await seal(author, { title: "The plans", file });
  await author.goto(link.replace("/p/", "/seals/"));
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this")).toBeVisible();

  const friend = await visitor(browser);
  const friendProblems = watch(friend);
  await friend.goto(link);
  await expect(friend.getByText(/^This is exactly what was sealed on/)).toBeVisible();
  await expect
    .poll(() => friend.locator("img.preview").evaluate((img: HTMLImageElement) => img.naturalWidth))
    .toBe(1);
  const [saved] = await Promise.all([
    friend.waitForEvent("download"),
    friend.getByRole("button", { name: "Save file" }).click(),
  ]);
  expect(saved.suggestedFilename()).toBe("photo of plans.png");
  expect((await read(saved)).equals(png)).toBe(true);
  expect(friendProblems).toEqual([]);
  await friend.context().close();
});

test("someone who keeps the original can't leave without the key file", async ({ browser }) => {
  const sent: string[] = [];
  author.on("request", (request) => sent.push(request.postData() ?? ""));
  const download = author.waitForEvent("download");
  const link = await seal(author, { title: "Kept", text: "only I know", mine: true });
  const key = await (await download).path();

  await expect(author.getByText("First, make sure you have your key file")).toBeVisible();
  await author.goBack();
  await expect(author.getByText("First, make sure you have your key file")).toBeVisible();
  await expect(author.getByRole("link", { name: "New", exact: true })).toHaveCount(0);
  await author.getByRole("button", { name: "I have it" }).click();

  const { salt } = JSON.parse((await fs.readFile(key)).toString());
  expect(sent.filter((body) => body.includes("only I know") || body.includes(salt))).toEqual([]);

  await author.goto(link.replace("/p/", "/seals/"));
  await openSeal(author);
  const dialog = author.getByRole("alertdialog", { name: "Open the seal?" });
  await expect(dialog.getByRole("button", { name: "Show everyone" })).toBeDisabled();
  await dialog.locator("input[type=file]").first().setInputFiles(key);
  await dialog.getByText("Show the original here too (optional)").click();
  await dialog.getByLabel("The original, exactly as you sealed it").fill("only I knew");
  await dialog.getByRole("button", { name: "Show everyone" }).click();
  await expect(dialog.getByText(/isn't what you sealed/)).toBeVisible();
  await dialog.getByLabel("The original, exactly as you sealed it").fill("only I know");
  await dialog.getByRole("button", { name: "Show everyone" }).click();

  const friend = await visitor(browser);
  await expect(author.getByText("Everyone with your link can see this")).toBeVisible();
  await friend.goto(link);
  await expect(friend.locator(".content")).toHaveText("only I know");
  await friend.context().close();
});

test("a withdrawn seal says so", async ({ browser }) => {
  const link = await seal(author, { title: "Second thoughts", text: "never mind" });
  await author.goto(link.replace("/p/", "/seals/"));
  await author.getByRole("button", { name: "Withdraw…" }).click();
  await author.getByRole("button", { name: "Delete the original" }).click();
  await expect(author.getByText("Escrow has deleted what it had.")).toBeVisible();

  const friend = await visitor(browser);
  await friend.goto(link);
  await expect(friend.getByText(/^Withdrawn on .* It was never opened\.$/)).toBeVisible();
  await friend.goto("/p/zoo-zoo-zoo-zoo-zoo-zoo");
  await expect(friend.getByText("We can't find that seal")).toBeVisible();
  await friend.goto(link.replace("/p/", "/seals/"));
  await expect(friend.getByRole("button", { name: /Sign in with face/ })).toBeVisible();
  await friend.context().close();
});

test("a session that ends doesn't lose what was typed", async () => {
  await author.getByRole("link", { name: "New", exact: true }).click();
  await author.getByLabel("Your text").fill("still here");
  await author.getByLabel("Title").fill("Interrupted");
  await author.context().clearCookies();
  await author.getByRole("button", { name: "Seal it" }).click();
  await author.getByRole("alert").getByRole("button", { name: "Sign in" }).click();
  await expect(author.getByRole("alert")).toHaveCount(0);
  await author.getByRole("button", { name: "Seal it" }).click();
  await expect(author.getByRole("heading", { name: "It's sealed" })).toBeVisible();
});

test("a second passkey can be added and removed", async () => {
  await author.goto("/passkeys");
  await expect(author.getByText("You have only one passkey")).toBeVisible();
  // The same device can't be added twice.
  await author.getByRole("button", { name: "Add a passkey" }).click();
  await expect(author.getByText("This device already has a passkey for your account.")).toBeVisible();

  await addPasskeyDevice(author, "usb");
  await author.getByRole("button", { name: "Add a passkey" }).click();
  await expect(author.getByRole("heading", { name: "Passkey 2" })).toBeVisible();
  await author.getByRole("button", { name: "Remove…" }).last().click();
  await author.getByRole("button", { name: "Remove passkey" }).click();
  await expect(author.getByText("You have only one passkey")).toBeVisible();
});

test("it fits on a phone", async ({ browser }) => {
  const link = await seal(author, { title: "Small", text: "small" });
  const context = await browser.newContext({
    viewport: { width: 360, height: 740 },
    storageState: await author.context().storageState(),
  });
  const phone = await context.newPage();
  const pages = ["/", "/new", "/check", "/passkeys", link, link.replace("/p/", "/seals/")];
  for (const address of pages) {
    await phone.goto(address);
    await expect(phone.getByRole("heading").first()).toBeVisible();
    const spare = await phone.evaluate(
      () => document.documentElement.clientWidth - document.documentElement.scrollWidth,
    );
    expect(spare, address).toBe(0);
  }
  await context.close();
});

test("someone who is invited can make an account, once", async ({ browser }) => {
  await author.getByRole("button", { name: /Your account/ }).click();
  await author.getByRole("menuitem", { name: "Invite people" }).click();
  await author.getByRole("button", { name: "Make an invite" }).click();
  const link = await author.locator(".message b").innerText();
  expect(link).toMatch(/\/join#[\w-]{22}$/);
  await expect(author.getByText(/^Not used yet/)).toBeVisible();

  const guest = await visitor(browser);
  const guestProblems = watch(guest);
  await addPasskeyDevice(guest);
  const requests: string[] = [];
  guest.on("request", (request) => requests.push(request.url()));
  await guest.goto(link);
  await guest.getByRole("button", { name: "Create my account" }).click();
  await expect(guest.getByText("You haven't sealed anything yet")).toBeVisible();
  // The invite is in no address the server saw, nor the one now showing.
  const token = new URL(link).hash.slice(1);
  expect(requests.length).toBeGreaterThan(0);
  expect(requests.map((url) => url.split("#")[0]).filter((url) => url.includes(token))).toEqual([]);
  expect(new URL(guest.url()).hash).toBe("");

  await guest.getByRole("button", { name: /Your account/ }).click();
  await expect(guest.getByRole("menuitem", { name: "Ways to sign in" })).toBeVisible();
  await expect(guest.getByRole("menuitem", { name: "Invite people" })).toHaveCount(0);
  await guest.goto("/invites");
  await expect(guest.getByText("Make an invite")).toHaveCount(0);
  expect(guestProblems).toEqual([]);

  const late = await visitor(browser);
  await addPasskeyDevice(late);
  await late.goto(link);
  await late.getByRole("button", { name: "Create my account" }).click();
  await expect(late.getByRole("alert")).toContainText("Ask for a new one");
  await late.goto("/sign-in");
  await expect(late.getByText("You need an invite link")).toBeVisible();

  await author.reload();
  await expect(author.getByText(/^Used\./)).toBeVisible();
  await author.getByRole("button", { name: "Make an invite" }).click();
  await author.getByRole("button", { name: "Cancel…" }).click();
  await author.getByRole("button", { name: "Cancel invite" }).click();
  await expect(author.getByText(/^Not used yet/)).toHaveCount(0);
  await expect(author.locator(".message")).toHaveCount(0);
});

test("without guess prevention, the original is all anybody needs", async ({ browser }) => {
  const text = "Heads";
  const link = await seal(author, { title: "Coin toss", text, mine: true, guessable: true });
  // There is no key to save, and nothing stops them leaving.
  await expect(author.getByText("Keep an exact copy of the original")).toBeVisible();
  await expect(author.getByText(/key file/)).toHaveCount(0);

  const friend = await visitor(browser);
  const friendProblems = watch(friend);
  await friend.goto(link);
  await expect(friend.getByText("or guesses it, can already check it")).toBeVisible();
  await friend.getByRole("link", { name: "I've been sent the original" }).click();
  await expect(friend.getByText("Now add what they gave you")).toBeVisible();
  await friend.getByLabel("What they gave you").fill("Tails");
  await expect(friend.getByText("No, this is different")).toBeVisible();
  await friend.getByLabel("What they gave you").fill(text);
  await expect(friend.getByText("Yes, it's the same")).toBeVisible();

  // The same words always make the same seal, so there can only be one.
  await author.getByRole("link", { name: "New", exact: true }).click();
  await author.getByLabel("Your text").fill(text);
  await author.getByLabel("Title").fill("Again");
  await author.getByRole("switch", { name: /Prevent guessing/ }).uncheck({ force: true });
  await author.getByRole("button", { name: "Seal it" }).click();
  await expect(author.getByText("You've already sealed exactly this")).toBeVisible();

  await author.getByRole("link", { name: "My seals" }).click();
  await author.getByRole("link", { name: "Coin toss" }).click();
  await openSeal(author);
  const dialog = author.getByRole("alertdialog", { name: "Open the seal?" });
  await dialog.getByLabel("The original, exactly as you sealed it").fill(text);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this")).toBeVisible();
  await expect(author.getByRole("button", { name: "Save key file" })).toHaveCount(0);
  await friend.goto(link);
  await expect(friend.locator(".content")).toHaveText(text);
  await friend.getByText("Technical details").click();
  await expect(friend.getByText("None, because guessing isn't prevented")).toBeVisible();
  expect(friendProblems).toEqual([]);
});

test("Escrow can keep the original of a seal anyone can check", async ({ browser }) => {
  const link = await seal(author, { title: "Best of three", text: "Two heads", guessable: true });
  await author.getByRole("link", { name: "My seals" }).click();
  await author.getByRole("link", { name: "Best of three" }).click();
  await expect(author.getByText("Two heads")).toBeVisible();
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this")).toBeVisible();
  const friend = await visitor(browser);
  await friend.goto(link);
  await expect(friend.getByText(/^This is exactly what was sealed on/)).toBeVisible();
});
