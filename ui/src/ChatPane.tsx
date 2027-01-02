import { createMemo, Show } from "solid-js";

import { Composer } from "./Composer";
import { MessageList } from "./MessageList";
import { chatIn, type Connection, me } from "./store";

interface Props {
  connection: Connection;
  /** Must stay the same. */
  channelId: number;
  loadOlder: () => void;
  join: () => void;
  draft: string;
  setDraft: (text: string) => void;
}

/** One channel's chat, and where to add to it. */
export function ChatPane(props: Props) {
  const nameOf = (id: number | undefined) =>
    props.connection.channels.find((channel) => channel.id === id)?.name ?? "";
  const name = () => nameOf(props.channelId);
  /** The channel we are in, if it isn't this one. */
  const elsewhere = () => {
    const channelId = me(props.connection)?.channelId;
    return channelId === props.channelId ? undefined : channelId;
  };
  // So that other news, such as someone joining, doesn't disturb the list.
  const chat = createMemo(() => chatIn(props.connection, props.channelId));

  let list!: HTMLElement;
  let input!: HTMLTextAreaElement;

  function join() {
    // The button is about to go, and would take the focus with it.
    input.focus();
    props.join();
  }

  return (
    <div class="chat">
      <header class="chat-header">
        <h2 class="name"># {name()}</h2>
        <Show when={elsewhere()}>
          {(channelId) => (
            <>
              <span class="elsewhere name">You are in #{nameOf(channelId())}</span>
              <button
                type="button"
                class="join"
                onClick={join}
                aria-label={`Join voice chat in #${name()}`}
              >
                Join voice chat
              </button>
            </>
          )}
        </Show>
      </header>
      <MessageList
        ref={(element) => (list = element)}
        channelName={name()}
        chat={chat()}
        loadOlder={props.loadOlder}
      />
      <Composer
        ref={(element) => (input = element)}
        channelId={props.channelId}
        channelName={name()}
        text={props.draft}
        setText={props.setDraft}
        // From the bottom, the list follows our message when it arrives.
        onSend={() => (list.scrollTop = list.scrollHeight)}
      />
    </div>
  );
}
