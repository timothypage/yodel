// What is on screen while connected, and how updates change it. Plain functions,
// so that they can be tested without a browser.

import type { Channel, Message, Update, User } from "./generated";

export interface Connection {
  /** Which of the users is us. */
  userId: number;
  /** In the order they joined. */
  users: User[];
  /** Oldest first. */
  channels: Channel[];
  /** Why there is no voice, if there isn't. */
  voiceProblem: string | null;
  /** By channel ID. Only has channels with something to remember. */
  chats: Record<number, Chat>;
}

/** What we have of a channel's chat: everything from some message onwards. */
export interface Chat {
  /** By ascending ID, each once. */
  messages: Message[];
  older: Older;
}

/**
 * What we know about messages older than the ones we have. After `failed`, only
 * the user may ask again, or we would keep asking forever.
 */
export type Older = "unknown" | "loading" | "failed" | "some" | "none";

const NO_CHAT: Chat = { messages: [], older: "unknown" };

/** Replaces the item with the same ID, or adds it at the end. */
function put<T extends { id: number }>(items: T[], item: T): T[] {
  return items.some((i) => i.id === item.id)
    ? items.map((i) => (i.id === item.id ? item : i))
    : [...items, item];
}

/** Adds messages that may be older, newer, or ones we have already. */
function merge(held: Message[], added: Message[]): Message[] {
  const ids = new Set(held.map((message) => message.id));
  const missing = added.filter((message) => !ids.has(message.id));
  return missing.length ? [...held, ...missing].sort((a, b) => a.id - b.id) : held;
}

function withChat(connection: Connection, channelId: number, chat: Partial<Chat>): Connection {
  const changed = { ...chatIn(connection, channelId), ...chat };
  return { ...connection, chats: { ...connection.chats, [channelId]: changed } };
}

/** Notes that we asked for older messages. */
export function loadingOlder(connection: Connection, channelId: number): Connection {
  return withChat(connection, channelId, { older: "loading" });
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
    return { userId, users, channels, voiceProblem, chats: {} };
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
    case "chat": {
      const { message } = update;
      const { messages } = chatIn(connection, message.channelId);
      return withChat(connection, message.channelId, { messages: merge(messages, [message]) });
    }
    case "history": {
      const { channelId, messages, more } = update;
      const failed = more && messages.length === 0;
      return withChat(connection, channelId, {
        messages: merge(chatIn(connection, channelId).messages, messages),
        older: failed ? "failed" : more ? "some" : "none",
      });
    }
    // Not shown yet.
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

/** The same object until something about the chat changes. */
export function chatIn(connection: Connection, channelId: number): Chat {
  return connection.chats[channelId] ?? NO_CHAT;
}
