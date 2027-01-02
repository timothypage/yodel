import { expect, test } from "vitest";

import type { Message, Update, User } from "./generated";
import { apply, chatIn, type Connection, loadingOlder, me, usersIn, view } from "./store";

const LOBBY = 1;
const CHESS = 2;
const tim: User = { id: 10, nickname: "tim", channelId: LOBBY };
const nova: User = { id: 11, nickname: "nova", channelId: LOBBY };

const snapshot: Update = {
  type: "snapshot",
  userId: tim.id,
  users: [tim],
  channels: [{ id: LOBBY, name: "lobby" }],
  mic: "off",
  deafened: false,
  voiceProblem: null,
};

/** The state after a snapshot and then these. */
function after(...updates: Update[]): Connection {
  const state = [snapshot, ...updates].reduce(apply, undefined as Connection | undefined);
  if (!state) throw new Error("not connected");
  return state;
}

test("people join, move, and leave", () => {
  const joined: Update = { type: "userJoined", user: nova };
  expect(usersIn(after(joined), LOBBY)).toEqual([tim, nova]);

  const moved: Update = { type: "userMoved", user: { ...nova, channelId: CHESS } };
  expect(usersIn(after(joined, moved), LOBBY)).toEqual([tim]);
  expect(usersIn(after(joined, moved), CHESS).map((u) => u.nickname)).toEqual(["nova"]);

  // As they were just before leaving, so only the ID counts.
  const left: Update = { type: "userLeft", user: { ...nova, channelId: CHESS } };
  expect(after(joined, moved, left).users).toEqual([tim]);
});

test("events that are already in the snapshot change nothing", () => {
  const channel = { id: LOBBY, name: "lobby" };
  const state = after({ type: "userJoined", user: tim }, { type: "channelCreated", channel });
  expect(state).toEqual(after());
});

test("we move like anyone else", () => {
  const state = after({ type: "userMoved", user: { ...tim, channelId: CHESS } });
  expect(me(state)?.channelId).toBe(CHESS);
});

test("a new snapshot replaces everything", () => {
  const state = after(
    { type: "userJoined", user: nova },
    { type: "voiceFailed", reason: "unplugged" },
    snapshot,
  );
  expect(state).toEqual(after());
});

test("nothing is left after disconnecting, whatever still arrives", () => {
  const ended = apply(after(), { type: "disconnected", reason: "gone" });
  expect(ended).toBeUndefined();
  expect(apply(ended, { type: "userJoined", user: nova })).toBeUndefined();
});

function message(id: number, channelId = LOBBY): Message {
  return { id, channelId, author: "nova", text: `message ${id}`, tsUnixMs: id };
}

const live = (id: number, channelId?: number): Update => ({
  type: "chat",
  message: message(id, channelId),
});

const page = (ids: number[], more: boolean): Update => ({
  type: "history",
  channelId: LOBBY,
  messages: ids.map((id) => message(id)),
  more,
});

const ids = (state: Connection, channelId = LOBBY) =>
  chatIn(state, channelId).messages.map((m) => m.id);

test("live messages that are also in a page appear once, in order", () => {
  const state = after(live(5), live(7), page([3, 4, 5], true), live(8));
  expect(ids(state)).toEqual([3, 4, 5, 7, 8]);
  expect(chatIn(state, LOBBY).older).toBe("some");
});

test("a repeated page changes nothing", () => {
  const once = after(page([3, 4], true), page([1, 2], false));
  const twice = apply(once, page([1, 2], false));
  expect(ids(once)).toEqual([1, 2, 3, 4]);
  expect(twice).toEqual(once);
});

test("messages we have stay the same objects, so they aren't drawn again", () => {
  const before = after(live(5));
  const state = apply(before, page([4, 5], false))!;
  expect(chatIn(state, LOBBY).messages[1]).toBe(chatIn(before, LOBBY).messages[0]);
});

test("channels have their own messages", () => {
  const state = after(live(1), live(2, CHESS), live(3));
  expect(ids(state)).toEqual([1, 3]);
  expect(ids(state, CHESS)).toEqual([2]);
  expect(chatIn(state, CHESS).older).toBe("unknown");
});

test("a failed page is not the end, and not an empty channel", () => {
  const loading = loadingOlder(after(live(5)), LOBBY);
  expect(chatIn(loading, LOBBY).older).toBe("loading");

  const failed = apply(loading, page([], true))!;
  expect(chatIn(failed, LOBBY).older).toBe("failed");
  expect(ids(failed)).toEqual([5]);

  expect(chatIn(after(page([], false)), LOBBY).older).toBe("none");
});

test("channels we aren't viewing get unread marks, until viewed", () => {
  const state = after(live(1), live(2, CHESS), live(3, CHESS));
  expect(state.unread).toEqual([CHESS]);

  const viewing = view(state, CHESS);
  expect(viewing.unread).toEqual([]);
  expect(apply(viewing, live(4, CHESS))!.unread).toEqual([]);
  expect(apply(viewing, live(5))!.unread).toEqual([LOBBY]);
});

test("history doesn't count as unread", () => {
  expect(apply(view(after(), CHESS), page([1, 2], false))!.unread).toEqual([]);
});

test("viewing and being somewhere are separate", () => {
  const viewing = view(after(), CHESS);
  expect(me(viewing)?.channelId).toBe(LOBBY);
  const moved = apply(after(), { type: "userMoved", user: { ...tim, channelId: CHESS } })!;
  expect(moved.viewed).toBe(LOBBY);
});

test("errors are kept, except when the chat itself shows them", () => {
  const error: Update = { type: "error", reason: "disk full" };
  expect(after(error).error).toBe("disk full");
  expect(after(error, page([], true)).error).toBeNull();
});
