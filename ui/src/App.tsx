import { createSignal, Show } from "solid-js";

import { ConnectScreen } from "./ConnectScreen";
import type { Login } from "./login";

export function App() {
  const [login, setLogin] = createSignal<Login>();

  return (
    <Show when={login()} fallback={<ConnectScreen onConnected={setLogin} />}>
      {(login) => (
        // The channels and chat go here.
        <main class="connected">
          <h1>Connected</h1>
          <p>
            {login().nickname} on {login().server}
          </p>
        </main>
      )}
    </Show>
  );
}
