// @file App.tsx
// oracle: react=loop
// #419, #422: the named function `notifications.show()` runs dispatches
// `notify` at the window, which the effect's listener hears: the state counts
// up at every commit of an effect with no deps.
import { useEffect, useState } from "react";
import { notifications } from "./store";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("notify", on);
    return () => window.removeEventListener("notify", on);
  }, []);
  useEffect(() => {
    notifications.show("hi");
  });
  return <i>{n}</i>;
}

// @file store.ts
const queue: string[] = [];
export function showNotification(message: string) {
  queue.push(message);
  window.dispatchEvent(new window.CustomEvent("notify"));
}
export function hideNotification() {
  queue.length = 0;
}
export const notifications = {
  show: showNotification,
  hide: hideNotification,
} as const;
