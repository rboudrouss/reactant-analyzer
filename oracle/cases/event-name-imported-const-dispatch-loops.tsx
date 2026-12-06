// @file App.tsx
// oracle: react=loop
// #419: the same listener, and an effect with no deps of the same component
// that dispatches that very name through a utility taking it as a parameter:
// the listener counts the state up at every commit.
import { useEffect, useState } from "react";
import { SEND_EVENT_NAME } from "./names";
import { useListenToBrowserEvent } from "./listen";
import { dispatchBrowserEvent } from "./dispatch";

export function App() {
  const [n, setN] = useState(0);
  useListenToBrowserEvent({
    eventName: SEND_EVENT_NAME,
    onBrowserEvent: () => setN((k) => k + 1),
  });
  useEffect(() => {
    dispatchBrowserEvent(SEND_EVENT_NAME);
  });
  return <i>{n}</i>;
}

// @file names.ts
export const SEND_EVENT_NAME = "agent-chat-send";

// @file dispatch.ts
export const dispatchBrowserEvent = (eventName: string) => {
  window.dispatchEvent(new window.CustomEvent(eventName));
};

// @file listen.ts
import { useEffect } from "react";

export const useListenToBrowserEvent = ({
  eventName,
  onBrowserEvent,
}: {
  eventName: string;
  onBrowserEvent: (e: Event) => void;
}) => {
  useEffect(() => {
    window.addEventListener(eventName, onBrowserEvent);
    return () => window.removeEventListener(eventName, onBrowserEvent);
  }, [eventName, onBrowserEvent]);
};
