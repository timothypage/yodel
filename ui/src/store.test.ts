import { expect, test } from "vitest";

import type { Update, User } from "./generated";
import { apply, type Connection, me, usersIn } from "./store";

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
