import { For, Show } from "solid-js";

import { CreateChannel } from "./CreateChannel";
import { type Connection, me, usersIn } from "./store";

interface Props {
  connection: Connection;
  view: (channelId: number) => void;
  create: (name: string) => Promise<number>;
}

/** Every channel, with who is in it. */
export function Sidebar(props: Props) {
  return (
    <nav aria-labelledby="channels-heading">
      <CreateChannel create={props.create} onCreated={props.view} />
      <ul class="channels">
        <For each={props.connection.channels}>
          {(channel) => (
            <li>
              <button
                type="button"
                class="channel"
                aria-current={props.connection.viewed === channel.id ? "true" : undefined}
                onClick={() => props.view(channel.id)}
              >
                <span class="name"># {channel.name}</span>
                <Show when={me(props.connection)?.channelId === channel.id}>
                  <span class="here">(you)</span>
                </Show>
                <Show when={props.connection.unread.includes(channel.id)}>
                  <span class="unread" role="img" aria-label="unread" />
                </Show>
              </button>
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
