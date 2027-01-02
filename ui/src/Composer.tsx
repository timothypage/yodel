import { createSignal, onMount, Show } from "solid-js";

import { errorText, sendChat } from "./backend";
import { tooLongBy } from "./message";

interface Props {
  /** Gets the text field. */
  ref: (element: HTMLTextAreaElement) => void;
  channelId: number;
  channelName: string;
  /** Kept by the parent, as it has to outlive this. */
  text: string;
  setText: (text: string) => void;
  /** Called just before sending. */
  onSend: () => void;
}

export function Composer(props: Props) {
  const [error, setError] = createSignal<string>();
  let input!: HTMLTextAreaElement;

  /** What would be sent. */
  const message = () => props.text.trim();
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
    props.setText("");
    setError(undefined);
    props.onSend();
    try {
      await sendChat(props.channelId, sent);
    } catch (e) {
      // This may be gone by now, if another channel is viewed, but not the draft.
      props.setText(props.text ? `${sent}\n${props.text}` : sent);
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
          {`${props.text}\u200b`}
        </div>
        <textarea
          ref={(element) => {
            input = element;
            props.ref(element);
          }}
          rows={1}
          value={props.text}
          onInput={(e) => {
            props.setText(e.currentTarget.value);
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
