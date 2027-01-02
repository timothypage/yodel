// Stands in for the Rust side. Playwright runs this before the page's own
// scripts; see `vite.fake.config.ts`.

import { mockIPC } from "@tauri-apps/api/mocks";

import type { Message, Snapshot, Update } from "../src/generated";

/** How the tests see and steer the fake, as `window.fake`. */
export interface Fake {
  /** Every call the page has made, in order, except for those it makes by itself. */
  calls: { command: string; args: unknown }[];
  /** Lets a connection to `slow.test` go ahead. */
  answer: () => void;
  /** What the next subscriber is told first, or nothing if not connected. */
  snapshot: Snapshot | undefined;
  /** What the server has stored, oldest first. Connecting to `busy.test` fills it. */
  messages: Message[];
  /** Whether the server can't read its history. */
  historyFails: boolean;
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
  messages: [],
  historyFails: false,
  send(update) {
    if (!subscriber) throw new Error("the page has not subscribed");
    // As Rust does. The page puts them in order by their index.
    const { runCallback } = (window as any).__TAURI_INTERNALS__;
    runCallback(subscriber.id, { index: subscriber.sent++, message: update });
  },
};
window.fake = fake;

mockIPC(async (command, args) => {
  if (command !== "subscribe" && command !== "get_history") fake.calls.push({ command, args });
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
    case "send_chat": {
      const { channelId, text } = args as { channelId: number; text: string };
      if (text === "fail") throw "not connected";
      const id = (fake.messages.at(-1)?.id ?? 0) + 1;
      const message = { id, channelId, author: "tim", text, tsUnixMs: Date.now() };
      fake.messages.push(message);
      fake.send({ type: "chat", message });
      return;
    }
    case "get_history":
      getHistory(args as { channelId: number; before: number | null });
      return;
    case "join": {
      const { channelId } = args as { channelId: number };
      const { userId, users } = fake.snapshot!;
      const user = users.find((user) => user.id === userId)!;
      user.channelId = channelId;
      fake.send({ type: "userMoved", user: { ...user } });
      return;
    }
    case "create_channel": {
      const { name } = args as { name: string };
      if (!name) throw "channel name is empty";
      const { channels } = fake.snapshot!;
      if (channels.some((channel) => channel.name === name)) {
        fake.send({ type: "error", reason: `#${name} already exists` });
        return;
      }
      const channel = { id: channels.length + 1, name };
      channels.push(channel);
      fake.send({ type: "channelCreated", channel });
      return;
    }
    default:
      throw `the fake backend has no command "${command}"`;
  }
});

const PAGE_MESSAGES = 50;

function getHistory({ channelId, before }: { channelId: number; before: number | null }) {
  if (fake.historyFails) {
    fake.send({ type: "error", reason: "the server couldn't read the history" });
    fake.send({ type: "history", channelId, messages: [], more: true });
    return;
  }
  const older = fake.messages.filter(
    (m) => m.channelId === channelId && (before === null || m.id < before),
  );
  const messages = older.slice(-PAGE_MESSAGES);
  fake.send({ type: "history", channelId, messages, more: older.length > messages.length });
}

// Like Rust, this rejects with a plain string.
async function connect({ server, nickname }: { server: string; nickname: string }) {
  if (server === "slow.test") await answered;
  if (nickname.length > 32) throw "server refused: nickname is longer than 32 characters";
  if (server === "busy.test") {
    // 160 messages, one an hour, so there are several days.
    const start = new Date(2025, 11, 20, 9, 30).getTime();
    fake.messages = Array.from({ length: 160 }, (_, i) => ({
      id: i + 1,
      channelId: 1,
      author: i % 3 ? "nova" : "tim",
      text: `message ${i + 1}`,
      tsUnixMs: start + i * 3_600_000,
    }));
  }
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
