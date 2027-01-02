// What is on screen while connected, and how updates change it. Plain functions,
// so that they can be tested without a browser.

import type { Channel, Update, User } from "./generated";

export interface Connection {
  /** Which of the users is us. */
  userId: number;
  /** In the order they joined. */
  users: User[];
  /** Oldest first. */
  channels: Channel[];
  /** Why there is no voice, if there isn't. */
  voiceProblem: string | null;
}

/** Replaces the item with the same ID, or adds it at the end. */
function put<T extends { id: number }>(items: T[], item: T): T[] {
  return items.some((i) => i.id === item.id)
    ? items.map((i) => (i.id === item.id ? item : i))
    : [...items, item];
}

/**
 * Takes in an update. Returns `undefined` when not connected.
 *
 * The first events after a snapshot may already be in it, so seeing one twice
 * must do no harm.
 */
export function apply(
  connection: Connection | undefined,
  update: Update,
): Connection | undefined {
  if (update.type === "snapshot") {
    const { userId, users, channels, voiceProblem } = update;
    return { userId, users, channels, voiceProblem };
  }
  if (!connection) return undefined;
  switch (update.type) {
    case "userJoined":
    case "userMoved":
      return { ...connection, users: put(connection.users, update.user) };
    case "userLeft":
      return {
        ...connection,
        users: connection.users.filter((user) => user.id !== update.user.id),
      };
    case "channelCreated":
      return { ...connection, channels: put(connection.channels, update.channel) };
    case "voiceFailed":
      return { ...connection, voiceProblem: update.reason };
    case "disconnected":
      return undefined;
    // Not shown yet.
    case "chat":
    case "history":
    case "error":
    case "talking":
      return connection;
  }
}

export function me(connection: Connection): User | undefined {
  return connection.users.find((user) => user.id === connection.userId);
}

export function usersIn(connection: Connection, channelId: number): User[] {
  return connection.users.filter((user) => user.channelId === channelId);
}
