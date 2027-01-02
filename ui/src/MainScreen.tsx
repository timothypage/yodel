import { Show } from "solid-js";

import { disconnect } from "./backend";
import { Sidebar } from "./Sidebar";
import { type Connection, me } from "./store";

export function MainScreen(props: { connection: Connection }) {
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
      </main>
    </div>
  );
}
