// Stands in for the Rust side. Playwright runs this before the page's own
// scripts; see `vite.fake.config.ts`.

import { mockIPC } from "@tauri-apps/api/mocks";

/** How the tests see and steer the fake, as `window.fake`. */
export interface Fake {
  /** Every call the page has made, in order. */
  calls: { command: string; args: unknown }[];
  /** Lets a connection to `slow.test` go ahead. */
  answer: () => void;
}

declare global {
  interface Window {
    fake: Fake;
  }
}

let answer!: () => void;
const answered = new Promise<void>((resolve) => (answer = resolve));

window.fake = { calls: [], answer };

mockIPC(async (command, args) => {
  window.fake.calls.push({ command, args });
  switch (command) {
    case "connect":
      return connect(args as { server: string; nickname: string });
    default:
      throw `the fake backend has no command "${command}"`;
  }
});

// Like Rust, this rejects with a plain string.
async function connect({ server, nickname }: { server: string; nickname: string }) {
  if (server === "slow.test") await answered;
  if (nickname.length > 32) throw "server refused: nickname is longer than 32 characters";
}
