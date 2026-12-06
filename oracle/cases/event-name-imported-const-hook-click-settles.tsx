// @file App.tsx
// oracle: react=converges
// #419: a window listener registered through a hook, its name an imported
// string constant, hears that event only. The effect clicks a button after
// every commit: a click fires no such event, so the listener never runs.
import { useEffect, useRef, useState } from "react";
import { SEND_EVENT_NAME } from "./names";
import { useListenToBrowserEvent } from "./listen";

function Listener() {
  const [n, setN] = useState(0);
  useListenToBrowserEvent({
    eventName: SEND_EVENT_NAME,
    onBrowserEvent: () => setN((k) => k + 1),
  });
  return <i>{n}</i>;
}

export function App() {
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    ref.current?.click();
  });
  return (
    <div>
      <Listener />
      <button ref={ref}>go</button>
    </div>
  );
}

// @file names.ts
export const SEND_EVENT_NAME = "agent-chat-send";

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
