import { createSignal, onMount, Show } from "solid-js";

import { errorText, subscribe } from "./backend";
import { ConnectScreen } from "./ConnectScreen";
import type { Update } from "./generated";
import { MainScreen } from "./MainScreen";
import { apply, type Connection } from "./store";

export function App() {
  const [connection, setConnection] = createSignal<Connection>();
  // We may be connected already, if the webview was reloaded. Until we know,
  // nothing is shown.
  const [checked, setChecked] = createSignal(false);
  /** Why there is no connection, if there is more to say than that. */
  const [reason, setReason] = createSignal<string>();

  function onUpdate(update: Update) {
    if (update.type === "disconnected") setReason(update.reason ?? undefined);
    setConnection((connection) => apply(connection, update));
  }

  onMount(async () => {
    try {
      await subscribe(onUpdate);
    } catch (e) {
      setReason(errorText(e));
    }
    setChecked(true);
  });

  async function onConnected() {
    setReason(undefined);
    if (!(await subscribe(onUpdate))) throw new Error("the connection was lost");
  }

  return (
    <Show when={checked()}>
      <Show
        when={connection()}
        fallback={<ConnectScreen reason={reason()} onConnected={onConnected} />}
      >
        {(connection) => <MainScreen connection={connection()} />}
      </Show>
    </Show>
  );
}
