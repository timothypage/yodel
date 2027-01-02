// Small questions about messages.

import { MAX_CHAT_BYTES, type Message } from "./generated";

/** Times don't always go up, because the server's clock can jump. */
export function startsDay(messages: Message[], index: number): boolean {
  const message = messages[index];
  const previous = messages[index - 1];
  if (!message) return false;
  return !previous || dateOf(previous).toDateString() !== dateOf(message).toDateString();
}

function dateOf(message: Message): Date {
  return new Date(message.tsUnixMs);
}

// Unlike `Intl.DateTimeFormat`, these don't throw if a server sends nonsense.

export function dayText(message: Message, now = new Date()): string {
  const date = dateOf(message);
  return date.toLocaleDateString(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    year: date.getFullYear() === now.getFullYear() ? undefined : "numeric",
  });
}

export function timeText(message: Message): string {
  return dateOf(message).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

/** How many characters have to go from the end before the text can be sent. */
export function tooLongBy(text: string): number {
  const fits = new TextEncoder().encodeInto(text, new Uint8Array(MAX_CHAT_BYTES)).read;
  return [...text.slice(fits)].length;
}
