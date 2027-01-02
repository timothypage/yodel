import { For, Show } from "solid-js";

import { type Connection, me, usersIn } from "./store";

/** Every channel, with who is in it. */
export function Sidebar(props: { connection: Connection }) {
  return (
    <nav aria-labelledby="channels-heading">
      <h2 id="channels-heading">Channels</h2>
      <ul class="channels">
        <For each={props.connection.channels}>
          {(channel) => (
            <li>
              <div class="channel">
                <span class="name"># {channel.name}</span>
                <Show when={me(props.connection)?.channelId === channel.id}>
                  <span class="here">(you)</span>
                </Show>
              </div>
              <ul class="people" aria-label={`People in ${channel.name}`}>
                <For each={usersIn(props.connection, channel.id)}>
                  {(user) => <li class="name">{user.nickname}</li>}
                </For>
              </ul>
            </li>
          )}
        </For>
      </ul>
    </nav>
  );
}
