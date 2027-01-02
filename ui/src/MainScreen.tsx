import { createMemo, createSignal, Show } from "solid-js";

import { disconnect } from "./backend";
import { ChatPane } from "./ChatPane";
import { Sidebar } from "./Sidebar";
import { type Connection, me } from "./store";

export interface Actions {
  /** Asks for older messages, unless that is already happening. */
  loadOlder: (channelId: number) => void;
  /** Shows a channel's chat, without moving there. */
  view: (channelId: number) => void;
  /** Moves us to a channel. */
  join: (channelId: number) => void;
  /** Creates a channel and returns its ID. Rejects with the reason if it can't. */
  create: (name: string) => Promise<number>;
  dismissError: () => void;
}

interface Props {
  connection: Connection;
  actions: Actions;
}

export function MainScreen(props: Props) {
  const viewed = createMemo(() => props.connection.viewed);
  /** What was typed but not sent, by channel ID. */
  const [drafts, setDrafts] = createSignal<Record<number, string>>({});

  return (
    <div class="main-screen">
      <div class="sidebar">
        <Sidebar
          connection={props.connection}
          view={props.actions.view}
          create={props.actions.create}
        />
        <footer class="self">
          <span class="name">{me(props.connection)?.nickname}</span>
          <button type="button" class="small" onClick={() => void disconnect()}>
            Disconnect
          </button>
        </footer>
      </div>
      <main>
        <Show when={props.connection.voiceProblem}>
          {(problem) => (
            <p class="notice" role="status">
              Voice is unavailable, but chat still works. ({problem()})
            </p>
          )}
        </Show>
        <Show when={props.connection.error}>
          {(error) => (
            <div class="notice">
              <span class="error" role="alert">
                {error()}
              </span>
              <button type="button" class="small" onClick={() => props.actions.dismissError()}>
                Dismiss
              </button>
            </div>
          )}
        </Show>
        {/* Keyed, so that each channel starts afresh, at the bottom. */}
        <Show when={viewed()} keyed>
          {(channelId) => (
            <ChatPane
              connection={props.connection}
              channelId={channelId}
              loadOlder={() => props.actions.loadOlder(channelId)}
              join={() => props.actions.join(channelId)}
              draft={drafts()[channelId] ?? ""}
              setDraft={(text) => setDrafts((drafts) => ({ ...drafts, [channelId]: text }))}
            />
          )}
        </Show>
      </main>
    </div>
  );
}
