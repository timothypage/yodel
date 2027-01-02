// What the tests have in common.

import { type Page, test as base } from "@playwright/test";

import type { Update } from "../src/generated";

/** Like Playwright's, but every page has the fake backend. */
export const test = base.extend({
  page: async ({ page }, use) => {
    await page.addInitScript({ path: "dist-fake/fake-backend.js" });
    await use(page);
  },
});

export const server = (page: Page) => page.getByLabel("Server");
export const nickname = (page: Page) => page.getByLabel("Nickname");
export const connectButton = (page: Page) => page.getByRole("button", { name: /^Connect/ });
export const channels = (page: Page) => page.getByRole("navigation", { name: "Channels" });
export const channel = (page: Page, name: string) =>
  channels(page).getByRole("button", { name: new RegExp(`^# ${name}`) });
export const peopleIn = (page: Page, channel: string) =>
  page.getByRole("list", { name: `People in ${channel}` }).getByRole("listitem");

export const messageList = (page: Page) => page.getByRole("region", { name: /^Messages in/ });
export const messages = (page: Page) => messageList(page).getByRole("article");
export const composer = (page: Page) => page.getByRole("textbox", { name: /^Message #/ });

export async function connect(page: Page, address = "example.com") {
  await page.goto("/");
  await server(page).fill(address);
  await nickname(page).fill("tim");
  await connectButton(page).click();
  await channels(page).waitFor();
}

export const send = (page: Page, update: Update) =>
  page.evaluate((update) => window.fake.send(update), update);
export const calls = (page: Page) => page.evaluate(() => window.fake.calls);
