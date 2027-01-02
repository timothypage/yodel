import { createSignal, onMount, Show } from "solid-js";

import { errorText, sendChat } from "./backend";
import { tooLongBy } from "./message";

interface Props {
  channelId: number;
  channelName: string;
  /** Called just before sending. */
  onSend: () => void;
}

export function Composer(props: Props) {
  const [text, setText] = createSignal("");
  const [error, setError] = createSignal<string>();
  let input!: HTMLTextAreaElement;

  /** What would be sent. */
  const message = () => text().trim();
  const problem = () => {
    const excess = tooLongBy(message());
    if (!excess) return error();
    const characters = excess === 1 ? "1 character" : `${excess.toLocaleString()} characters`;
    return `This is too long to send. Shorten it by ${characters}, or split it up.`;
  };

  onMount(() => input.focus());

  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== "Enter" || event.shiftKey) return;
    // Enter also confirms text in an input method. WebKit reports that one only
    // after composing has ended, but still with the key code for it.
    if (event.isComposing || event.keyCode === 229) return;
    event.preventDefault();
    void send();
  }

  async function send() {
    const sent = message();
    if (!sent || tooLongBy(sent)) return;
    // At once, or what is typed in the meantime would be lost.
    setText("");
    setError(undefined);
    props.onSend();
    try {
      await sendChat(props.channelId, sent);
    } catch (e) {
      setText((typed) => (typed ? `${sent}\n${typed}` : sent));
      setError(`Not sent: ${errorText(e)}`);
    }
  }

  return (
    <div class="composer">
      <Show when={problem()}>
        <p id="composer-problem" class="error" role="alert">
          {problem()}
        </p>
      </Show>
      <div class="field">
        {/* Makes the field as tall as the text. Measuring the textarea instead
            means shrinking it for a moment, which scrolls the messages. */}
        <div class="copy" aria-hidden="true">
          {`${text()}\u200b`}
        </div>
        <textarea
          ref={input}
          rows={1}
          value={text()}
          onInput={(e) => {
            setText(e.currentTarget.value);
            setError(undefined);
          }}
          onKeyDown={onKeyDown}
          placeholder={`Message #${props.channelName}`}
          aria-label={`Message #${props.channelName}`}
          aria-invalid={problem() !== undefined}
          aria-describedby={problem() ? "composer-problem" : undefined}
        />
      </div>
    </div>
  );
}
