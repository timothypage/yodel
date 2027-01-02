// Stands in for the Rust side. Playwright runs this before the page's own
// scripts; see `vite.fake.config.ts`.

import { mockIPC } from "@tauri-apps/api/mocks";

import type { Snapshot, Update } from "../src/generated";

/** How the tests see and steer the fake, as `window.fake`. */
export interface Fake {
  /** Every call the page has made, in order, except for `subscribe`. */
  calls: { command: string; args: unknown }[];
  /** Lets a connection to `slow.test` go ahead. */
  answer: () => void;
  /** What the next subscriber is told first, or nothing if not connected. */
  snapshot: Snapshot | undefined;
  /** Tells the page that something happened. */
  send: (update: Update) => void;
}

declare global {
  interface Window {
    fake: Fake;
  }
}

let answer!: () => void;
const answered = new Promise<void>((resolve) => (answer = resolve));

/** The page's latest `Channel`, and how many updates it has had. */
let subscriber: { id: number; sent: number } | undefined;

const fake: Fake = {
  calls: [],
  answer,
  snapshot: undefined,
  send(update) {
    if (!subscriber) throw new Error("the page has not subscribed");
    // As Rust does. The page puts them in order by their index.
    const { runCallback } = (window as any).__TAURI_INTERNALS__;
    runCallback(subscriber.id, { index: subscriber.sent++, message: update });
  },
};
window.fake = fake;

mockIPC(async (command, args) => {
  if (command !== "subscribe") fake.calls.push({ command, args });
  switch (command) {
    case "connect":
      return connect(args as { server: string; nickname: string });
    case "disconnect":
      fake.snapshot = undefined;
      fake.send({ type: "disconnected", reason: null });
      return;
    case "subscribe": {
      if (!fake.snapshot) return false;
      const { onUpdate } = args as { onUpdate: { id: number } };
      subscriber = { id: onUpdate.id, sent: 0 };
      fake.send({ type: "snapshot", ...fake.snapshot });
      return true;
    }
    default:
      throw `the fake backend has no command "${command}"`;
  }
});

// Like Rust, this rejects with a plain string.
async function connect({ server, nickname }: { server: string; nickname: string }) {
  if (server === "slow.test") await answered;
  if (nickname.length > 32) throw "server refused: nickname is longer than 32 characters";
  fake.snapshot = {
    userId: 10,
    users: [
      { id: 9, nickname: "nova", channelId: 1 },
      { id: 10, nickname, channelId: 1 },
    ],
    channels: [
      { id: 1, name: "lobby" },
      { id: 2, name: "chess" },
    ],
    mic: server === "silent.test" ? "unavailable" : "off",
    deafened: false,
    voiceProblem: server === "silent.test" ? "no microphone found" : null,
  };
}
