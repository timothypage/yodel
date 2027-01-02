// Every call to the Rust side goes through here. The tests replace what is
// behind `invoke`, and not this module.

import { invoke } from "@tauri-apps/api/core";

/** Joins a server. Rejects with the reason, in words. */
export function connect(server: string, nickname: string): Promise<void> {
  return invoke("connect", { server, nickname });
}

/** What to show when a call fails. Rust sends its errors as plain strings. */
export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
