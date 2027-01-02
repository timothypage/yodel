// Generated from crates/yodel-app/src/update.rs. To update it, run:
//   UPDATE_TYPES=1 cargo test -p yodel-app types

/** In UTF-8. */
export const MAX_CHAT_BYTES = 16384;

export type Update = { "type": "snapshot" } & Snapshot | { "type": "userJoined", user: User, } | { "type": "userLeft", user: User, } | { "type": "userMoved", user: User, } | { "type": "channelCreated", channel: Channel, } | { "type": "chat", message: Message, } | { "type": "history", channelId: number, messages: Array<Message>, more: boolean, } | { "type": "error", reason: string, } | { "type": "talking", userId: number, talking: boolean, } | { "type": "voiceFailed", reason: string, } | { "type": "disconnected", reason: string | null, };

export type Snapshot = { 
/**
 * Which of the users is us.
 */
userId: number, 
/**
 * In the order they joined.
 */
users: Array<User>, 
/**
 * Oldest first.
 */
channels: Array<Channel>, mic: Mic, deafened: boolean, 
/**
 * Why there is no voice, if there isn't.
 */
voiceProblem: string | null, };

export type Mic = "unavailable" | "failed" | "off" | "on";

export type User = { id: number, nickname: string, channelId: number, };

export type Channel = { id: number, name: string, };

export type Message = { id: number, channelId: number, author: string, 
/**
 * Untrusted. Only ever show it as text.
 */
text: string, tsUnixMs: number, };
