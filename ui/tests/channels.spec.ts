import { expect, type Page } from "@playwright/test";

import {
  calls,
  channel,
  channels,
  composer,
  connect,
  messageList,
  messages,
  peopleIn,
  send,
  test,
} from "./page";

const CHESS = 2;

const live = (page: Page, id: number, channelId: number, text: string) =>
  send(page, {
    type: "chat",
    message: { id, channelId, author: "nova", text, tsUnixMs: Date.now() },
  });

const commands = async (page: Page) => (await calls(page)).map((call) => call.command);
const joinButton = (page: Page) => page.getByRole("button", { name: "Join voice chat in #chess" });
const createButton = (page: Page) => page.getByRole("button", { name: "Create a channel" });
const nameField = (page: Page) => page.getByLabel("Channel name");

test("viewing a channel doesn't move us there, but lets us write", async ({ page }) => {
  await connect(page);
  await expect(channel(page, "lobby")).toHaveAttribute("aria-current", "true");
  await expect(joinButton(page)).toHaveCount(0);

  await channel(page, "chess").click();
  await expect(channel(page, "chess")).toHaveAttribute("aria-current", "true");
  await expect(channel(page, "lobby")).not.toHaveAttribute("aria-current");
  await expect(channel(page, "lobby")).toContainText("(you)");
  await expect(page.getByText("You are in #lobby")).toBeVisible();
  await expect(peopleIn(page, "chess")).toHaveCount(0);

  await expect(composer(page)).toBeFocused();
  await page.keyboard.type("anyone?");
  await page.keyboard.press("Enter");
  await expect(messages(page)).toContainText("anyone?");
  expect((await calls(page)).slice(1)).toEqual([
    { command: "send_chat", args: { channelId: CHESS, text: "anyone?" } },
  ]);
});

test("Join moves us there", async ({ page }) => {
  await connect(page);
  await channel(page, "chess").click();
  await joinButton(page).click();
  await expect(peopleIn(page, "chess")).toHaveText(["tim"]);
  await expect(channel(page, "chess")).toContainText("(you)");
  await expect(joinButton(page)).toHaveCount(0);
  await expect(composer(page)).toBeFocused();
  expect((await calls(page)).at(-1)).toEqual({ command: "join", args: { channelId: CHESS } });
});

test("unread marks go away on viewing", async ({ page }) => {
  await connect(page);
  const unread = channels(page).getByRole("img", { name: "unread" });
  await live(page, 1, 1, "in the lobby");
  await expect(messages(page)).toHaveCount(1);
  await expect(unread).toHaveCount(0);

  await live(page, 2, CHESS, "checkmate");
  await expect(channel(page, "chess").getByRole("img", { name: "unread" })).toBeVisible();
  await expect(messages(page)).toHaveCount(1);

  await channel(page, "chess").click();
  await expect(messages(page)).toContainText("checkmate");
  await expect(unread).toHaveCount(0);
});

test("each channel keeps its draft", async ({ page }) => {
  await connect(page);
  await composer(page).fill("for the lobby");
  await channel(page, "chess").click();
  await expect(composer(page)).toHaveValue("");
  await composer(page).fill("for chess");

  await channel(page, "lobby").click();
  await expect(composer(page)).toHaveValue("for the lobby");
  await composer(page).press("Enter");
  await expect(composer(page)).toHaveValue("");

  await channel(page, "chess").click();
  await expect(composer(page)).toHaveValue("for chess");
});

test("creates a channel and shows it, without moving there", async ({ page }) => {
  await connect(page);
  await createButton(page).click();
  await expect(nameField(page)).toBeFocused();
  await page.keyboard.type(" #Games ");
  await page.keyboard.press("Enter");

  await expect(channel(page, "games")).toHaveAttribute("aria-current", "true");
  await expect(nameField(page)).toHaveCount(0);
  await expect(messageList(page)).toContainText("Nobody has written in #games yet.");
  await expect(composer(page)).toBeFocused();
  expect(await commands(page)).toEqual(["connect", "create_channel"]);
});

test("a channel that can't be created says why, beside the field", async ({ page }) => {
  await connect(page);
  await createButton(page).click();
  await nameField(page).press("Enter");
  await expect(channels(page).getByRole("alert")).toHaveText("channel name is empty");

  await nameField(page).fill("chess");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await nameField(page).press("Enter");
  await expect(channels(page).getByRole("alert")).toHaveText("#chess already exists");
  await expect(page.getByRole("alert")).toHaveCount(1);

  // It can be tried again, or given up.
  await nameField(page).fill("chess-2");
  await nameField(page).press("Enter");
  await expect(channel(page, "chess-2")).toBeVisible();
  await createButton(page).click();
  await nameField(page).press("Escape");
  await expect(nameField(page)).toHaveCount(0);
  await expect(createButton(page)).toBeFocused();
});

test("other errors are shown until dismissed", async ({ page }) => {
  await connect(page);
  await send(page, { type: "error", reason: "something broke" });
  await expect(page.getByRole("alert")).toHaveText("something broke");
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
});
