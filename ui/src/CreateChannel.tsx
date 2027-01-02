import { createSignal, onMount, Show } from "solid-js";

import { errorText } from "./backend";

interface Props {
  /** Returns the new channel's ID. Rejects with the reason if it can't. */
  create: (name: string) => Promise<number>;
  onCreated: (channelId: number) => void;
}

/** The heading of the channel list, with a button that opens a small form. */
export function CreateChannel(props: Props) {
  const [open, setOpen] = createSignal(false);
  let button!: HTMLButtonElement;

  function close() {
    setOpen(false);
    button.focus();
  }

  return (
    <>
      <div class="channels-header">
        <h2 id="channels-heading">Channels</h2>
        <button
          ref={button}
          type="button"
          class="small"
          aria-label="Create a channel"
          title="Create a channel"
          aria-expanded={open()}
          onClick={() => setOpen(!open())}
        >
          +
        </button>
      </div>
      <Show when={open()}>
        <Form
          create={props.create}
          onCreated={(channelId) => {
            close();
            // Takes the focus to its chat.
            props.onCreated(channelId);
          }}
          onCancel={close}
        />
      </Show>
    </>
  );
}

function Form(props: Props & { onCancel: () => void }) {
  const [name, setName] = createSignal("");
  const [waiting, setWaiting] = createSignal(false);
  const [error, setError] = createSignal<string>();
  let input!: HTMLInputElement;

  onMount(() => input.focus());

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (waiting()) return;
    setError(undefined);
    setWaiting(true);
    try {
      props.onCreated(await props.create(name()));
    } catch (e) {
      setError(errorText(e));
      setWaiting(false);
      input.focus();
    }
  }

  return (
    <form
      class="create-channel"
      onSubmit={submit}
      onKeyDown={(e) => e.key === "Escape" && !e.isComposing && props.onCancel()}
    >
      <label>
        Channel name
        <input
          ref={input}
          value={name()}
          onInput={(e) => {
            setName(e.currentTarget.value);
            setError(undefined);
          }}
          readOnly={waiting()}
          autocomplete="off"
          autocapitalize="off"
          spellcheck={false}
          aria-invalid={error() !== undefined}
          aria-describedby={error() ? "create-problem" : undefined}
        />
      </label>
      <Show when={error()}>
        <p id="create-problem" class="error" role="alert">
          {error()}
        </p>
      </Show>
      {/* Not `disabled`, which would take the focus away. */}
      <button type="submit" class="small" aria-disabled={waiting()}>
        {waiting() ? "Creating…" : "Create"}
      </button>
    </form>
  );
}
