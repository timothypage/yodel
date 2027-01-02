import { createMemo, Show } from "solid-js";

import { disconnect } from "./backend";
import { ChatPane } from "./ChatPane";
import { Sidebar } from "./Sidebar";
import { type Connection, me } from "./store";

interface Props {
  connection: Connection;
  loadOlder: (channelId: number) => void;
}

export function MainScreen(props: Props) {
  const channelId = createMemo(() => me(props.connection)?.channelId);

  return (
    <div class="main-screen">
      <div class="sidebar">
        <Sidebar connection={props.connection} />
        <footer class="self">
          <span class="name">{me(props.connection)?.nickname}</span>
          <button type="button" onClick={() => void disconnect()}>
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
        {/* Keyed, so that each channel starts afresh, at the bottom. */}
        <Show when={channelId()} keyed>
          {(channelId) => (
            <ChatPane
              connection={props.connection}
              channelId={channelId}
              loadOlder={() => props.loadOlder(channelId)}
            />
          )}
        </Show>
      </main>
    </div>
  );
}
