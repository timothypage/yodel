import { createSignal, onMount, Show } from "solid-js";

import { connect, errorText } from "./backend";
import { findProblem, rememberedLogin, rememberLogin } from "./login";

interface Props {
  /** Why we are back here, if the connection was lost. */
  reason: string | undefined;
  /** Shows what we connected to. Rejects if that fails. */
  onConnected: () => Promise<void>;
}

export function ConnectScreen(props: Props) {
  const remembered = rememberedLogin();
  const [server, setServer] = createSignal(remembered.server);
  const [nickname, setNickname] = createSignal(remembered.nickname);
  const [connecting, setConnecting] = createSignal(false);
  const [error, setError] = createSignal(props.reason);

  let serverInput!: HTMLInputElement;
  let nicknameInput!: HTMLInputElement;
  let button!: HTMLButtonElement;

  // So that someone who has been here before only has to press Enter.
  onMount(() => {
    const first = !server() ? serverInput : !nickname() ? nicknameInput : button;
    first.focus();
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (connecting()) return;

    const login = { server: server().trim(), nickname: nickname().trim() };
    const problem = findProblem(login);
    if (problem) {
      setError(problem.text);
      (problem.field === "server" ? serverInput : nicknameInput).focus();
      return;
    }

    setError(undefined);
    setConnecting(true);
    try {
      await connect(login.server, login.nickname);
      // Only now, so that a typo doesn't replace an address that works.
      rememberLogin(login);
      await props.onConnected();
    } catch (e) {
      setError(errorText(e));
      setConnecting(false);
    }
  }

  return (
    <main class="connect">
      <h1>Yodel</h1>
      <form onSubmit={submit} noValidate>
        <label>
          Server
          <input
            ref={serverInput}
            value={server()}
            onInput={(e) => setServer(e.currentTarget.value)}
            readOnly={connecting()}
            placeholder="example.com"
            autocomplete="off"
            autocapitalize="off"
            spellcheck={false}
          />
        </label>
        <label>
          Nickname
          <input
            ref={nicknameInput}
            value={nickname()}
            onInput={(e) => setNickname(e.currentTarget.value)}
            readOnly={connecting()}
            autocomplete="off"
            spellcheck={false}
          />
        </label>
        <Show when={error()}>
          <p class="error" role="alert">
            {error()}
          </p>
        </Show>
        {/* Not `disabled`, which would take the focus away. */}
        <button ref={button} type="submit" aria-disabled={connecting()}>
          {connecting() ? "Connecting…" : "Connect"}
        </button>
      </form>
    </main>
  );
}
