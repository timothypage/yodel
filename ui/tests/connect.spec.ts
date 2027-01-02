import { expect, type Page, test } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript({ path: "dist-fake/fake-backend.js" });
  await page.goto("/");
});

const server = (page: Page) => page.getByLabel("Server");
const nickname = (page: Page) => page.getByLabel("Nickname");
const button = (page: Page) => page.getByRole("button");
const connected = (page: Page) => page.getByRole("heading", { name: "Connected" });
const TOO_LONG = "x".repeat(33);
const calls = (page: Page) => page.evaluate(() => window.fake.calls);

test("connects with what was typed, from the keyboard alone", async ({ page }) => {
  await expect(server(page)).toBeFocused();
  await page.keyboard.type(" example.com:99 ");
  await page.keyboard.press("Tab");
  await page.keyboard.type("tim");
  await page.keyboard.press("Enter");

  await expect(connected(page)).toBeVisible();
  expect(await calls(page)).toEqual([
    { command: "connect", args: { server: "example.com:99", nickname: "tim" } },
  ]);
});

test("shows why it was refused, and can try again", async ({ page }) => {
  await server(page).fill("example.com");
  await nickname(page).fill(TOO_LONG);
  await button(page).click();
  await expect(page.getByRole("alert")).toHaveText(/nickname is longer than 32 characters/);
  await expect(server(page)).toHaveValue("example.com");

  await nickname(page).fill("tim");
  await button(page).click();
  await expect(connected(page)).toBeVisible();
});

test("asks for what is missing without calling the backend", async ({ page }) => {
  await button(page).click();
  await expect(page.getByRole("alert")).toHaveText("Enter the address of a server.");
  await expect(server(page)).toBeFocused();

  await server(page).fill("example.com");
  await button(page).click();
  await expect(page.getByRole("alert")).toHaveText("Enter a nickname.");
  await expect(nickname(page)).toBeFocused();
  expect(await calls(page)).toEqual([]);
});

test("can't be submitted twice", async ({ page }) => {
  await server(page).fill("slow.test");
  await nickname(page).fill("tim");
  await nickname(page).press("Enter");
  await expect(button(page)).toHaveText("Connecting…");

  await nickname(page).press("Enter");
  await button(page).click({ force: true });
  expect(await calls(page)).toHaveLength(1);

  await page.evaluate(() => window.fake.answer());
  await expect(connected(page)).toBeVisible();
  expect(await calls(page)).toHaveLength(1);
});

test("remembers the server and nickname that worked", async ({ page }) => {
  await server(page).fill("example.com");
  await nickname(page).fill("tim");
  await button(page).click();
  await expect(connected(page)).toBeVisible();

  await page.reload();
  await expect(server(page)).toHaveValue("example.com");
  await expect(nickname(page)).toHaveValue("tim");
  await expect(button(page)).toBeFocused();

  // One that was refused doesn't replace it.
  await nickname(page).fill(TOO_LONG);
  await button(page).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await page.reload();
  await expect(nickname(page)).toHaveValue("tim");
});
