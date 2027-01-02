import { createSignal, onMount, Show } from "solid-js";

import { createChannel, errorText, getHistory, join, subscribe } from "./backend";
import { ConnectScreen } from "./ConnectScreen";
import type { Update } from "./generated";
import { type Actions, MainScreen } from "./MainScreen";
import { apply, chatIn, type Connection, loadingOlder, view } from "./store";

export function App() {
  const [connection, setConnection] = createSignal<Connection>();
  // We may be connected already, if the webview was reloaded. Until we know,
  // nothing is shown.
  const [checked, setChecked] = createSignal(false);
  /** Why there is no connection, if there is more to say than that. */
  const [reason, setReason] = createSignal<string>();

  /** The channel we are waiting for the server to create. */
  let creating: { name: string; done: (id: number) => void; fail: (e: Error) => void } | undefined;

  function onUpdate(update: Update) {
    // Errors don't say what they are about, so this is a guess, but a good one.
    if (update.type === "error" && creating) {
      creating.fail(new Error(update.reason));
      creating = undefined;
      return;
    }
    if (update.type === "disconnected") {
      setReason(update.reason ?? undefined);
      creating = undefined;
    }
    setConnection((connection) => apply(connection, update));
    if (update.type === "channelCreated" && update.channel.name === creating?.name) {
      creating.done(update.channel.id);
      creating = undefined;
    }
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

  const actions: Actions = {
    loadOlder,
    view: (channelId) => setConnection((c) => c && view(c, channelId)),
    async join(channelId) {
      try {
        await join(channelId);
      } catch (e) {
        onUpdate({ type: "error", reason: errorText(e) });
      }
    },
    async create(typed) {
      // People will type names the way they are shown. The server lowercases
      // them too, and we have to recognize the channel when it arrives.
      const name = typed.trim().replace(/^#/, "").toLowerCase();
      const created = new Promise<number>((done, fail) => (creating = { name, done, fail }));
      try {
        // If this is fine, the answer comes as an update, maybe even before it.
        await Promise.all([created, createChannel(name)]);
      } catch (e) {
        creating = undefined;
        throw e;
      }
      return created;
    },
    dismissError: () => setConnection((c) => c && { ...c, error: null }),
  };

  return (
    <Show when={checked()}>
      <Show
        when={connection()}
        fallback={<ConnectScreen reason={reason()} onConnected={onConnected} />}
      >
        {(connection) => <MainScreen connection={connection()} actions={actions} />}
      </Show>
    </Show>
  );
}
