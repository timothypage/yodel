import { expect } from "@playwright/test";

import { calls, channels, connect, nickname, peopleIn, send, server, test } from "./page";

test("shows who is where, as it changes", async ({ page }) => {
  await connect(page);
  await expect(peopleIn(page, "lobby")).toHaveText(["nova", "tim"]);
  await expect(peopleIn(page, "chess")).toHaveCount(0);
  await expect(channels(page).getByText("(you)")).toHaveCount(1);

  const max = { id: 11, nickname: "max", channelId: 1 };
  await send(page, { type: "userJoined", user: max });
  await expect(peopleIn(page, "lobby")).toHaveText(["nova", "tim", "max"]);
  await send(page, { type: "userMoved", user: { ...max, channelId: 2 } });
  await expect(peopleIn(page, "lobby")).toHaveText(["nova", "tim"]);
  await expect(peopleIn(page, "chess")).toHaveText(["max"]);
  await send(page, { type: "userLeft", user: { ...max, channelId: 2 } });
  await expect(peopleIn(page, "chess")).toHaveCount(0);

  await send(page, { type: "channelCreated", channel: { id: 3, name: "games" } });
  await expect(channels(page).getByText("# games")).toBeVisible();
});

test("names are only ever text", async ({ page }) => {
  await connect(page);
  const nickname = "<img src=x><b>max</b>";
  await send(page, { type: "userJoined", user: { id: 11, nickname, channelId: 1 } });
  await expect(peopleIn(page, "lobby")).toHaveText(["nova", "tim", nickname]);
});

test("says when voice can't start, and when it stops", async ({ page }) => {
  await connect(page, "silent.test");
  await expect(page.getByRole("status")).toContainText("no microphone found");

  await connect(page);
  await expect(page.getByRole("status")).toHaveCount(0);
  await send(page, { type: "voiceFailed", reason: "it was unplugged" });
  await expect(page.getByRole("status")).toContainText("it was unplugged");
});

test("disconnecting goes back to the connect screen", async ({ page }) => {
  await connect(page);
  await page.getByRole("button", { name: "Disconnect" }).click();
  await expect(server(page)).toHaveValue("example.com");
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect((await calls(page)).map((call) => call.command)).toEqual(["connect", "disconnect"]);
});

test("losing the connection says why", async ({ page }) => {
  await connect(page);
  await send(page, { type: "disconnected", reason: "server is shutting down" });
  await expect(page.getByRole("alert")).toHaveText("server is shutting down");
  await expect(nickname(page)).toHaveValue("tim");
});

test("a reload finds the connection again", async ({ page }) => {
  await page.addInitScript(() => {
    window.fake.snapshot = {
      userId: 10,
      users: [{ id: 10, nickname: "tim", channelId: 1 }],
      channels: [{ id: 1, name: "lobby" }],
      mic: "off",
      deafened: false,
      voiceProblem: null,
    };
  });
  await page.goto("/");
  await expect(peopleIn(page, "lobby")).toHaveText(["tim"]);
  await expect(server(page)).toHaveCount(0);
});
