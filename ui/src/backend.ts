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

/** Sends chat to a channel, whether or not we are in it. */
export function sendChat(channelId: number, text: string): Promise<void> {
  return invoke("send_chat", { channelId, text });
}

/**
 * Asks for the newest messages older than `before`, or the newest of all. The
 * subscriber gets them as a `history` update.
 */
export function getHistory(channelId: number, before: number | null): Promise<void> {
  return invoke("get_history", { channelId, before });
}

/** Moves us to a channel, which turns the mic off. */
export function join(channelId: number): Promise<void> {
  return invoke("join", { channelId });
}

/**
 * Asks for a new channel. Rejects if the name can't be right. Otherwise the
 * subscriber gets a `channelCreated`, or an `error` if the server refused.
 */
export function createChannel(name: string): Promise<void> {
  return invoke("create_channel", { name });
}

/** What to show when a call fails. Rust sends its errors as plain strings. */
export function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
