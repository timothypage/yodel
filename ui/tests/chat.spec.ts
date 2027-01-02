import { expect, type Locator, type Page } from "@playwright/test";

import { calls, composer, connect, messageList, messages, send, test } from "./page";

const live = (page: Page, id: number, text: string) =>
  send(page, {
    type: "chat",
    message: { id, channelId: 1, author: "nova", text, tsUnixMs: Date.now() },
  });

/** How far something is from the top of the window. */
const top = async (locator: Locator) => (await locator.boundingBox())!.y;

const fromBottom = (page: Page) =>
  messageList(page).evaluate((e) => e.scrollHeight - e.scrollTop - e.clientHeight);

const message = (page: Page, id: number) =>
  messages(page).filter({ has: page.getByText(`message ${id}`, { exact: true }) });

test("Enter sends, and Shift+Enter adds a line", async ({ page }) => {
  await connect(page);
  await expect(messageList(page)).toContainText("Nobody has written in #lobby yet.");
  await expect(composer(page)).toBeFocused();

  const oneLine = (await composer(page).boundingBox())!.height;
  await page.keyboard.type("hello");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.type("there");
  expect((await composer(page).boundingBox())!.height).toBeGreaterThan(oneLine);
  await page.keyboard.press("Enter");

  await expect(messages(page)).toHaveCount(1);
  await expect(messages(page)).toContainText("tim");
  expect(await messages(page).locator("p").innerText()).toBe("hello\nthere");
  await expect(composer(page)).toHaveValue("");
  expect((await composer(page).boundingBox())!.height).toBe(oneLine);
  expect((await calls(page)).at(-1)).toEqual({
    command: "send_chat",
    args: { channelId: 1, text: "hello\nthere" },
  });
});

test("blank messages aren't sent, nor is text still being composed", async ({ page }) => {
  await connect(page);
  await composer(page).fill("  \n ");
  await composer(page).press("Enter");
  await composer(page).fill("に");
  // How WebKit reports the Enter that confirms text in an input method.
  await composer(page).dispatchEvent("keydown", { key: "Enter", keyCode: 229 });
  await composer(page).dispatchEvent("keydown", { key: "Enter", isComposing: true });
  await expect(composer(page)).toHaveValue("に");
  expect((await calls(page)).map((call) => call.command)).toEqual(["connect"]);
});

test("explains the length limit, and keeps what couldn't be sent", async ({ page }) => {
  await connect(page);
  await composer(page).fill("x".repeat(16 * 1024 + 2));
  await expect(page.getByRole("alert")).toContainText("Shorten it by 2 characters");
  await composer(page).press("Enter");
  expect(await calls(page)).toHaveLength(1);

  await composer(page).fill("fail");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await composer(page).press("Enter");
  await expect(page.getByRole("alert")).toHaveText("Not sent: not connected");
  await expect(composer(page)).toHaveValue("fail");
});

test("messages are only ever text", async ({ page }) => {
  await connect(page);
  const text = "<img src=x onerror=alert(1)><b>bold</b> &amp;";
  await live(page, 1, text);
  await expect(messages(page).locator("p")).toHaveText(text);
  await expect(messageList(page).locator("img, b")).toHaveCount(0);
});

test("scrolling back loads older messages without jumping", async ({ page }) => {
  await connect(page, "busy.test");
  await expect(messages(page)).toHaveCount(50);
  await expect(messages(page).last()).toBeInViewport();
  expect(await fromBottom(page)).toBeLessThan(1);

  // Message 111 is the oldest of the first page. It stays where it is while 50
  // more appear above it.
  // Measured in the same step, before anything can load.
  const before = await messageList(page).evaluate((e) => {
    e.scrollTop = 30;
    return e.querySelector("article")!.getBoundingClientRect().y;
  });
  await expect(messages(page)).toHaveCount(100);
  expect(Math.abs((await top(message(page, 111))) - before)).toBeLessThanOrEqual(1);

  // All the way, by keyboard.
  await messageList(page).focus();
  await expect(async () => {
    await page.keyboard.press("Home");
    await expect(message(page, 1)).toBeInViewport({ timeout: 200 });
  }).toPass();
  await expect(messages(page)).toHaveCount(160);
  await expect(messageList(page)).toContainText("This is where #lobby begins.");
  const days = messageList(page).getByText(/Dec/);
  await expect(days).toHaveCount(8);
  await expect(days.first()).toContainText("20");
});

test("follows new messages only from the bottom", async ({ page }) => {
  await connect(page, "busy.test");
  await expect(messages(page)).toHaveCount(50);
  await live(page, 1001, "one\ntwo\nthree");
  await expect(messages(page).last()).toContainText("three");
  expect(await fromBottom(page)).toBeLessThan(1);

  // Also when there is less room, as a message grows line by line.
  for (let line = 0; line < 5; line++) {
    await page.keyboard.type("x");
    await page.keyboard.press("Shift+Enter");
    await expect.poll(() => fromBottom(page)).toBeLessThan(1);
  }

  // Far enough from the top not to load anything.
  await messageList(page).evaluate((e) => (e.scrollTop -= 200));
  const before = await top(message(page, 155));
  await live(page, 1002, "unseen");
  await expect(messages(page).last()).toContainText("unseen");
  expect(await top(message(page, 155))).toBe(before);
  await expect(messages(page).last()).not.toBeInViewport();

  // Our own are the exception.
  await composer(page).fill("mine");
  await composer(page).press("Enter");
  await expect(messages(page).filter({ hasText: "mine" })).toBeInViewport();
  expect(await fromBottom(page)).toBeLessThan(1);

  // Sending several lines makes room just as the message arrives.
  await composer(page).fill("a\nb\nc\nd\ne");
  await expect.poll(() => fromBottom(page)).toBeLessThan(1);
  await composer(page).press("Enter");
  await expect(messages(page).last()).toContainText("e");
  expect(await fromBottom(page)).toBeLessThan(1);
});

test("a page that fails waits for Retry", async ({ page }) => {
  await connect(page, "busy.test");
  await expect(messages(page)).toHaveCount(50);
  await page.evaluate(() => (window.fake.historyFails = true));
  await messageList(page).evaluate((e) => (e.scrollTop = 0));
  await expect(messageList(page).getByRole("alert")).toHaveText("Couldn't load older messages.");
  await expect(messages(page)).toHaveCount(50);

  await page.evaluate(() => (window.fake.historyFails = false));
  await messageList(page).getByRole("button", { name: "Retry" }).click();
  await expect(messages(page)).toHaveCount(100);
  await expect(messageList(page)).toBeFocused();
});
