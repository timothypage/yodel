import { expect, test } from "vitest";

import { MAX_CHAT_BYTES, type Message } from "./generated";
import { dayText, startsDay, tooLongBy } from "./message";

/** Sent at this local time. */
function at(...time: [number, number, number, number, number]): Message {
  return { id: 1, channelId: 1, author: "tim", text: "", tsUnixMs: new Date(...time).getTime() };
}

test("a day starts at the first message and at midnight", () => {
  const messages = [
    at(2025, 11, 30, 23, 58),
    at(2025, 11, 30, 23, 59),
    at(2025, 11, 31, 0, 0),
    at(2025, 11, 31, 12, 0),
    // The same day of the month isn't the same day.
    at(2026, 0, 31, 12, 0),
  ];
  expect(messages.map((_, i) => startsDay(messages, i))).toEqual([true, false, true, false, true]);
});

test("the year is only mentioned when it isn't this one", () => {
  const message = at(2025, 11, 31, 12, 0);
  expect(dayText(message, new Date(2025, 0, 1))).not.toContain("2025");
  expect(dayText(message, new Date(2026, 0, 1))).toContain("2025");
});

test("a nonsense time does no harm", () => {
  expect(() => dayText({ ...at(2025, 0, 1, 0, 0), tsUnixMs: 1e300 })).not.toThrow();
});

test("the limit is in bytes, but the excess in characters", () => {
  expect(tooLongBy("x".repeat(MAX_CHAT_BYTES))).toBe(0);
  expect(tooLongBy("x".repeat(MAX_CHAT_BYTES + 3))).toBe(3);
  // Four bytes each, and two units of a JavaScript string.
  expect(tooLongBy("🎶".repeat(MAX_CHAT_BYTES / 4))).toBe(0);
  expect(tooLongBy("🎶".repeat(MAX_CHAT_BYTES / 4 + 2))).toBe(2);
});
