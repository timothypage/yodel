import { createMemo } from "solid-js";

import { Composer } from "./Composer";
import { MessageList } from "./MessageList";
import { chatIn, type Connection } from "./store";

interface Props {
  connection: Connection;
  /** Must stay the same. */
  channelId: number;
  loadOlder: () => void;
}

/** One channel's chat, and where to add to it. */
export function ChatPane(props: Props) {
  const name = () => props.connection.channels.find((c) => c.id === props.channelId)?.name ?? "";
  // So that other news, such as someone joining, doesn't disturb the list.
  const chat = createMemo(() => chatIn(props.connection, props.channelId));

  let list!: HTMLElement;

  return (
    <div class="chat">
      <h2 class="name"># {name()}</h2>
      <MessageList
        ref={(element) => (list = element)}
        channelName={name()}
        chat={chat()}
        loadOlder={props.loadOlder}
      />
      <Composer
        channelId={props.channelId}
        channelName={name()}
        // From the bottom, the list follows our message when it arrives.
        onSend={() => (list.scrollTop = list.scrollHeight)}
      />
    </div>
  );
}
