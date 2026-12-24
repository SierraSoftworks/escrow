import { createHmac } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";

import { expect, test, type Page } from "@playwright/test";

import {
  addPasskeyDevice,
  allowGuessing,
  openSeal,
  read,
  seal,
  setupToken,
  signOut,
  visitor,
  watch,
} from "./helpers";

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
  await author.getByRole("button", { name: "Create my account" }).click();
  await expect(author.getByText("Type the setup code first.")).toBeVisible();
  await author.getByLabel("Setup code").fill("wrong");
  await author.getByRole("button", { name: "Create my account" }).click();
  await expect(author.getByText("That isn't the setup code.")).toBeVisible();

  await author.getByLabel("Setup code").fill(await setupToken());
  await author.getByRole("button", { name: "Create my account" }).click();
  await expect(author.getByText("You haven't sealed anything yet")).toBeVisible();

  await signOut(author);
  await expect(author.getByRole("heading", { name: "Seal it now, show it later" })).toBeVisible();

  // Asking for a private page asks for a sign-in, and then carries on to it.
  await author.goto("/account");
  await author.getByRole("button", { name: "Use face, fingerprint or PIN" }).click();
  await expect(author.getByRole("heading", { name: "Ways to sign in" })).toBeVisible();
});

test("something can be sealed without an account", async ({ browser }) => {
  const page = await visitor(browser);
  const problems = watch(page);
  await page.goto("/");
  await page.getByRole("link", { name: "Seal something" }).click();
  await page.getByLabel("Your text").fill("The butler did it.");
  await page.getByLabel("Title").fill("Who did it");
  await page.getByRole("button", { name: /^You keep the original and the key/ }).click();
  // Escrow would keep it for them if they had an account.
  await expect(page.getByRole("radio", { name: /Escrow keeps it safe \(sign in first\)/ })).toBeDisabled();
  await expect(page.getByRole("radio", { name: /Escrow keeps the key/ })).toBeDisabled();
  await expect(page.getByRole("radio", { name: "I'll keep it and the key" })).toBeChecked();

  const sent: string[] = [];
  page.on("request", (request) => sent.push(request.postData() ?? ""));
  const [key] = await Promise.all([
    page.waitForEvent("download"),
    page.getByRole("button", { name: "Seal it" }).click(),
  ]);
  await expect(page.getByRole("heading", { name: "It's sealed" })).toBeVisible();
  await expect(page.getByText("because you weren't signed in")).toBeVisible();
  expect(await page.evaluate(() => window.scrollY)).toBe(0);
  const { salt } = JSON.parse((await read(key)).toString());
  expect(salt).toMatch(/^[0-9a-f]{64}$/);
  for (const body of sent) {
    expect(body).not.toContain("butler");
    expect(body).not.toContain(salt);
  }
  const link = (await page.locator(".message b").innerText()).trim();
  await page.getByRole("button", { name: "I have it" }).click();

  // It isn't promised to open here, and it can be checked.
  const reader = await visitor(browser);
  await reader.goto(link);
  await expect(reader.getByText("Not shown yet")).toBeVisible();
  await reader.getByRole("link", { name: "I've been sent the original" }).click();
  await reader.getByRole("textbox").last().fill("The butler did it.");
  await expect(reader.getByText("The original isn't enough for this seal.")).toBeVisible();
  const [chooser] = await Promise.all([
    reader.waitForEvent("filechooser"),
    reader.getByRole("button", { name: "Add key file" }).first().click(),
  ]);
  await chooser.setFiles(await key.path());
  await expect(reader.getByText("Yes, it's the same")).toBeVisible();
  expect(problems).toEqual([]);
});

test("signing in while sealing keeps what was written", async () => {
  await signOut(author);
  await author.goto("/new");
  await author.getByLabel("Your text").fill("Still here afterwards.");
  await author.getByLabel("Title").fill("Kept while signing in");
  await author.getByRole("button", { name: /^You keep the original and the key/ }).click();
  await author.locator("main").getByRole("button", { name: "Sign in" }).click();
  await expect(author.getByRole("radio", { name: /Escrow keeps it safe/ })).toBeChecked();
  await expect(author.getByLabel("Your text")).toHaveValue("Still here afterwards.");
  await author.getByRole("button", { name: "Seal it" }).click();
  await expect(author.getByRole("heading", { name: "It's sealed" })).toBeVisible();
  await expect(author.getByText("because you weren't signed in")).toHaveCount(0);

  // What they were writing isn't left for whoever is next.
  await author.getByRole("link", { name: "New seal" }).click();
  await author.getByLabel("Your text").fill("Private");
  await signOut(author);
  await expect(author.getByRole("heading", { name: "Seal it now, show it later" })).toBeVisible();
  await author.getByRole("link", { name: "Seal something" }).click();
  await expect(author.getByLabel("Your text")).toHaveValue("");

  await author.goto("/sign-in");
  await author.getByRole("button", { name: "Use face, fingerprint or PIN" }).click();
  await expect(author.getByRole("heading", { name: "Kept while signing in" })).toBeVisible();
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
  await expect(friend.getByText("Not opened yet")).toBeVisible();
  await expect(friend.getByText("Northfield")).toHaveCount(0);
  const words = await friend.locator(".words").innerText();
  await expect(friend.locator(".words")).toHaveCount(1);
  expect(link).toContain(words.replaceAll(" ", "-"));

  // The original on its own isn't enough before the seal is opened, but with the key file it is.
  await friend.getByRole("link", { name: "I've been sent the original" }).click();
  await friend.getByLabel("What they gave you").fill(text);
  await expect(friend.getByText("You also need the key file")).toBeVisible();
  await friend.locator("input[type=file]").first().setInputFiles((await key.path())!);
  await expect(friend.getByText("Yes, it's the same")).toBeVisible();
  await friend.getByLabel("What they gave you").fill(`${text}\n`);
  await expect(friend.getByText("Yes, apart from spacing")).toBeVisible();
  // It is drawn as the same seal, because only the spacing differs.
  await expect(friend.locator(".words")).toHaveText([words, words]);
  await friend.getByLabel("What they gave you").fill(text.replace("2-1", "3-1"));
  await expect(friend.getByText("No, this is different")).toBeVisible();
  await expect(friend.locator(".words").last()).not.toHaveText(words);

  // The list can go straight to the question, which is only asked once.
  await author.getByRole("link", { name: "My seals" }).first().click();
  await author.getByRole("link", { name: "Open… (My prediction)" }).click();
  await author.getByRole("alertdialog").getByRole("button", { name: "Cancel" }).click();
  expect(new URL(author.url()).search).toBe("");
  await expect(author.getByText("Northfield will win 2-1.")).toBeVisible();
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this.")).toBeVisible();

  await friend.goto(`${link}/${hmac}`);
  await expect(friend.getByText("Opened, and exactly what was sealed").first()).toBeVisible();
  await expect(friend.locator(".content")).toHaveText(text);

  // Now the six words are enough, even misspelt.
  await friend.goto("/check");
  await friend.getByLabel("The link or six words you were sent").fill(words.replace(/^(\w{4,})/, "$1x").toUpperCase());
  await friend.getByLabel("What they gave you").fill(text);
  await expect(friend.getByText("Yes, it's the same")).toBeVisible();

  await author.getByRole("button", { name: "Delete the original…" }).click();
  await author.getByRole("button", { name: "Delete the original", exact: true }).click();
  await expect(author.getByText(/^You opened this, and deleted it on/)).toBeVisible();
  await friend.goto(link);
  await expect(friend.getByText("Deleted", { exact: true })).toBeVisible();
  await expect(friend.getByText("Northfield")).toHaveCount(0);
  expect(friendProblems).toEqual([]);
  await friend.context().close();
});

test("a site that shows something else is caught", async ({ browser }) => {
  const link = await seal(author, { title: "Tampering", text: "the truth" });
  await author.goto(link.replace("/p/", "/seals/"));
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this.")).toBeVisible();

  const friend = await visitor(browser);
  await friend.route("**/content", (route) => route.fulfill({ body: "a lie" }));
  await friend.goto(link);
  await expect(friend.getByText("Opened, but this isn't what was sealed").first()).toBeVisible();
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
  await expect(author.getByText("Everyone with your link can see this.")).toBeVisible();

  const friend = await visitor(browser);
  const friendProblems = watch(friend);
  await friend.goto(link);
  await expect(friend.getByText("Opened, and exactly what was sealed").first()).toBeVisible();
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
  await expect(author.getByRole("link", { name: "New seal" })).toHaveCount(0);
  await author.getByRole("button", { name: "I have it" }).click();

  const { salt } = JSON.parse((await fs.readFile(key)).toString());
  expect(sent.filter((body) => body.includes("only I know") || body.includes(salt))).toEqual([]);

  // Somebody checking another seal is told, and not shown this one instead.
  const checker = await visitor(browser);
  const other = await seal(author, { title: "Another", text: "something else" });
  await checker.goto("/check");
  await checker.getByLabel("The link or six words you were sent").fill(other);
  await checker.getByLabel("What they gave you").fill("only I know");
  await expect(checker.getByText("You also need the key file")).toBeVisible();
  await checker.locator("input[type=file]").last().setInputFiles(key);
  await expect(checker.getByText("This key file is for another seal")).toBeVisible();
  await expect(checker.getByText("Yes, it's the same")).toHaveCount(0);
  await expect(checker.getByLabel("The link or six words you were sent")).toHaveValue(other);
  // On its own it says which seal it is for, and it is forgotten when they move to another.
  await checker.getByLabel("The link or six words you were sent").fill("");
  await checker.locator("input[type=file]").first().setInputFiles(key);
  await expect(checker.getByText("Yes, it's the same")).toBeVisible();
  await checker.getByLabel("The link or six words you were sent").fill(other);
  await expect(checker.getByText("You also need the key file")).toBeVisible();
  await checker.context().close();

  await author.goto(link.replace("/p/", "/seals/"));
  await openSeal(author);
  const dialog = author.getByRole("alertdialog", { name: "Open the seal?" });
  await dialog.getByRole("button", { name: "Show everyone" }).click();
  await expect(dialog.getByText("Add your key file first.")).toBeVisible();
  await dialog.locator("input[type=file]").first().setInputFiles(key);
  await dialog.getByText("Show the original here too (optional)").click();
  await dialog.getByLabel("The original, exactly as you sealed it").fill("only I knew");
  await dialog.getByRole("button", { name: "Show everyone" }).click();
  await expect(dialog.getByText(/isn't what you sealed/)).toBeVisible();
  await dialog.getByLabel("The original, exactly as you sealed it").fill("only I know");
  await dialog.getByRole("button", { name: "Show everyone" }).click();

  const friend = await visitor(browser);
  await expect(author.getByText("Everyone with your link can see this.")).toBeVisible();
  await friend.goto(link);
  await expect(friend.locator(".content")).toHaveText("only I know");
  await expect(friend.getByText("Kept by whoever sealed it")).toHaveCount(0);
  await friend.context().close();
});

test("someone can keep the original and leave the key with Escrow", async ({ browser }) => {
  const sent: string[] = [];
  author.on("request", (request) => sent.push(request.postData() ?? ""));
  const text = "kept at home";
  const link = await seal(author, { title: "Half kept", text, mine: "with Escrow's key" });
  // Nothing is lost if they leave, so nothing stops them.
  await expect(author.getByText("First, make sure you have your key file")).toHaveCount(0);
  await expect(author.getByText("Escrow is keeping the key")).toBeVisible();
  expect(sent.filter((body) => body.includes(text))).toEqual([]);

  await author.goto(link.replace("/p/", "/seals/"));
  await openSeal(author);
  await expect(author.getByRole("alertdialog").getByText("Add your key file")).toHaveCount(0);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("It's open")).toBeVisible();

  const friend = await visitor(browser);
  await friend.goto(link);
  await expect(friend.getByText("Escrow never had the original")).toBeVisible();
  await friend.getByRole("link", { name: "Check what you were given" }).click();
  await friend.getByLabel("What they gave you").fill(text);
  await expect(friend.getByText("Yes, it's the same")).toBeVisible();
  await friend.context().close();
});

test("a withdrawn seal says so", async ({ browser }) => {
  const link = await seal(author, { title: "Second thoughts", text: "never mind" });
  await author.goto(link.replace("/p/", "/seals/"));
  await author.getByRole("button", { name: "Withdraw this seal…" }).click();
  await author.getByRole("button", { name: "Withdraw", exact: true }).click();
  await expect(author.getByText(/^You withdrew this on/)).toBeVisible();

  const friend = await visitor(browser);
  await friend.goto(link);
  await expect(friend.getByText("Withdrawn, and never opened")).toBeVisible();
  await friend.goto("/p/zoo-zoo-zoo-zoo-zoo-zoo");
  await expect(friend.getByText("We can't find that seal")).toBeVisible();
  // They can type the words instead, even with a mistake.
  await friend.getByRole("button", { name: "Find it" }).click();
  await expect(friend.getByText("There's no seal with these words.")).toBeVisible();
  const words = new URL(link).pathname.split("/")[2].split("-");
  await friend.getByLabel("Six words").fill("only three words");
  await friend.getByRole("button", { name: "Find it" }).click();
  await expect(friend.getByText(/six words/).last()).toBeVisible();
  await friend.getByLabel("Six words").fill(words.join(" ").toUpperCase());
  await friend.getByRole("button", { name: "Find it" }).click();
  await expect(friend.getByRole("heading", { name: "Second thoughts" })).toBeVisible();
  await friend.goto(link.replace("/p/", "/seals/"));
  await expect(friend.getByRole("button", { name: "Use face, fingerprint or PIN" })).toBeVisible();
  await friend.context().close();
});

test("a session that ends doesn't lose what was typed", async () => {
  await author.getByRole("link", { name: "New seal" }).click();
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
  await author.goto("/account");
  await expect(author.getByText("Add a second way in")).toBeVisible();
  // The same device can't be added twice.
  await author.getByRole("button", { name: "Add a passkey" }).click();
  await expect(author.getByText("This device already has a passkey for your account.")).toBeVisible();

  await addPasskeyDevice(author, "usb");
  await author.getByRole("button", { name: "Add a passkey" }).click();
  await expect(author.getByRole("heading", { name: "Passkey 2" })).toBeVisible();
  await author.getByRole("button", { name: "Remove…" }).last().click();
  await author.getByRole("button", { name: "Remove passkey" }).click();
  await expect(author.getByText("Add a second way in")).toBeVisible();
});

test("it fits on a phone", async ({ browser }) => {
  const link = await seal(author, { title: "Small", text: "small" });
  const context = await browser.newContext({
    viewport: { width: 360, height: 740 },
    storageState: await author.context().storageState(),
  });
  const phone = await context.newPage();
  const pages = ["/", "/new", "/check", "/account", "/nowhere", link, link.replace("/p/", "/seals/")];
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
  await author.getByRole("button", { name: "Account menu" }).click();
  await author.getByRole("menuitem", { name: "Your account" }).click();
  await author.getByRole("button", { name: "Make an invite" }).click();
  const link = await author.getByLabel("Invite link").inputValue();
  expect(link).toMatch(/\/join#[\w-]{22}$/);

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

  // An address from before there was one account page.
  await guest.goto("/invites");
  await expect(guest.getByRole("heading", { name: "Ways to sign in" })).toBeVisible();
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
  await expect(author.getByText("Used", { exact: true })).toBeVisible();
  await author.getByRole("button", { name: "Make an invite" }).click();
  await author.getByRole("button", { name: "Cancel this invite…" }).click();
  await author.getByRole("button", { name: "Cancel invite" }).click();
  await expect(author.getByLabel("Invite link")).toHaveCount(0);
  await expect(author.getByText("Not used yet")).toHaveCount(0);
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
  await author.getByRole("link", { name: "New seal" }).click();
  await author.getByLabel("Your text").fill(text);
  await author.getByLabel("Title").fill("Again");
  await allowGuessing(author);
  await author.getByRole("button", { name: "Seal it" }).click();
  await expect(author.getByText("You've already sealed exactly this")).toBeVisible();

  await author.getByRole("link", { name: "My seals" }).first().click();
  await author.getByRole("link", { name: "Coin toss", exact: true }).click();
  await openSeal(author);
  const dialog = author.getByRole("alertdialog", { name: "Open the seal?" });
  await dialog.getByLabel("The original, exactly as you sealed it").fill(text);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this.")).toBeVisible();
  await expect(author.getByRole("button", { name: "Save key file" })).toHaveCount(0);
  await friend.goto(link);
  await expect(friend.locator(".content")).toHaveText(text);
  await friend.getByText("Technical details").click();
  await expect(friend.getByText("None, because guessing isn't prevented")).toBeVisible();
  expect(friendProblems).toEqual([]);
});

test("Escrow can keep the original of a seal anyone can check", async ({ browser }) => {
  const link = await seal(author, { title: "Best of three", text: "Two heads", guessable: true });
  await author.getByRole("link", { name: "My seals" }).first().click();
  await author.getByRole("link", { name: "Best of three", exact: true }).click();
  await expect(author.getByText("Two heads")).toBeVisible();
  await openSeal(author);
  await author.getByRole("button", { name: "Show everyone" }).click();
  await expect(author.getByText("Everyone with your link can see this.")).toBeVisible();
  const friend = await visitor(browser);
  await friend.goto(link);
  await expect(friend.getByText("Opened, and exactly what was sealed").first()).toBeVisible();
});
