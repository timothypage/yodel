import { createEffect, For, Match, on, onCleanup, onMount, Show, Switch } from "solid-js";

import { dayText, startsDay, timeText } from "./message";
import type { Chat } from "./store";

interface Props {
  /** Gets the element that scrolls. */
  ref: (element: HTMLElement) => void;
  channelName: string;
  chat: Chat;
  /** Asks for older messages, unless that is already happening. */
  loadOlder: () => void;
}

/** How far from the bottom still counts as being there, in pixels. */
const BOTTOM_SLACK = 20;

export function MessageList(props: Props) {
  let scroller!: HTMLElement;
  let content!: HTMLDivElement;

  /** How things were laid out when `settle` last ran. */
  let last:
    | { height: number; viewport: number; first: HTMLElement | null; firstTop: number }
    | undefined;

  /**
   * Called after anything changed size. Stays at the bottom if we were there,
   * and otherwise makes up for what was added above. Browsers can do the latter
   * themselves, but not every WebKit does, so the CSS turns it off.
   */
  function settle() {
    // More content or less room doesn't move `scrollTop`, so it still says where
    // we were. More room does, at the bottom, so then the new height counts.
    const viewport = Math.max(last?.viewport ?? 0, scroller.clientHeight);
    if (!last || scroller.scrollTop + viewport >= last.height - BOTTOM_SLACK) {
      scroller.scrollTop = scroller.scrollHeight;
    } else if (last.first) {
      scroller.scrollTop += last.first.offsetTop - last.firstTop;
    }
    // Not the list item, which loses its day line to an older message.
    const first = content.querySelector("article");
    last = {
      height: scroller.scrollHeight,
      viewport: scroller.clientHeight,
      first,
      firstTop: first?.offsetTop ?? 0,
    };
    loadIfNeeded();
  }

  /** Stays a screen ahead. Also fills the first one, which can't be scrolled. */
  function loadIfNeeded() {
    const { older } = props.chat;
    const nearTop = scroller.scrollTop < scroller.clientHeight;
    if (older === "unknown" || (older === "some" && nearTop)) props.loadOlder();
  }

  function retry() {
    // The button is about to go, and would take the focus with it.
    scroller.focus({ preventScroll: true });
    props.loadOlder();
  }

  createEffect(on(() => props.chat, settle));
  onMount(() => {
    const observer = new ResizeObserver(settle);
    observer.observe(scroller);
    observer.observe(content);
    onCleanup(() => observer.disconnect());
  });

  return (
    // Focusable, so that the keyboard can scroll it.
    <section
      ref={(element) => {
        scroller = element;
        props.ref(element);
      }}
      class="messages"
      aria-label={`Messages in ${props.channelName}`}
      tabIndex={0}
      onScroll={loadIfNeeded}
    >
      <div ref={content}>
        <div class="older">
          <Switch>
            <Match when={props.chat.older === "unknown" || props.chat.older === "loading"}>
              Loading…
            </Match>
            <Match when={props.chat.older === "failed"}>
              <span role="alert">Couldn't load older messages.</span>
              <button type="button" onClick={retry}>
                Retry
              </button>
            </Match>
            <Match when={props.chat.older === "none"}>
              {props.chat.messages.length
                ? `This is where #${props.channelName} begins.`
                : `Nobody has written in #${props.channelName} yet.`}
            </Match>
          </Switch>
        </div>
        <ol>
          <For each={props.chat.messages}>
            {(message, index) => (
              <li>
                <Show when={startsDay(props.chat.messages, index())}>
                  <div class="day">{dayText(message)}</div>
                </Show>
                <article>
                  <header>
                    <span class="name">{message.author}</span>
                    <span class="time">{timeText(message)}</span>
                  </header>
                  {/* From other people, so only ever text. */}
                  <p>{message.text}</p>
                </article>
              </li>
            )}
          </For>
        </ol>
      </div>
    </section>
  );
}
