// Every call to the Rust side goes through here. The tests replace what is
// behind `invoke`, and not this module.

import { Channel, invoke } from "@tauri-apps/api/core";

import type { Update } from "./generated";

/** Joins a server. Rejects with the reason, in words. */
export function connect(server: string, nickname: string): Promise<void> {
  return invoke("connect", { server, nickname });
}

/** Leaves the server. The subscriber hears about it like any other ending. */
export function disconnect(): Promise<void> {
  return invoke("disconnect");
}

/**
 * Passes on a snapshot and then everything that happens, in order, until called
 * again. Returns `false` if we aren't connected.
 */
export function subscribe(onUpdate: (update: Update) => void): Promise<boolean> {
  return invoke("subscribe", { onUpdate: new Channel<Update>(onUpdate) });
}

/** What to show when a call fails. Rust sends its errors as plain strings. */
export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
