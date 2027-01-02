import { createSignal, onMount, Show } from "solid-js";

import { errorText, getHistory, subscribe } from "./backend";
import { ConnectScreen } from "./ConnectScreen";
import type { Update } from "./generated";
import { MainScreen } from "./MainScreen";
import { apply, chatIn, type Connection, loadingOlder } from "./store";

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

  /** Asks for messages before the oldest one we have, unless we already did. */
  async function loadOlder(channelId: number) {
    const current = connection();
    if (!current) return;
    const { messages, older } = chatIn(current, channelId);
    if (older === "loading" || older === "none") return;
    setConnection(loadingOlder(current, channelId));
    try {
      await getHistory(channelId, messages[0]?.id ?? null);
    } catch {
      // As when the server can't.
      onUpdate({ type: "history", channelId, messages: [], more: true });
    }
  }

  return (
    <Show when={checked()}>
      <Show
        when={connection()}
        fallback={<ConnectScreen reason={reason()} onConnected={onConnected} />}
      >
        {(connection) => <MainScreen connection={connection()} loadOlder={loadOlder} />}
      </Show>
    </Show>
  );
}
