// @file App.tsx
// oracle: react=converges
// #419, #422: a module object constant whose members name functions of its
// file (`show: showNotification`): `notifications.show()` runs that function,
// which fires no event, so the field's `onFocus` never runs.
import { useEffect, useState } from "react";
import { notifications } from "./store";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    notifications.show("hi");
  });
  return <input value={n} onFocus={() => setN(n + 1)} readOnly />;
}

// @file store.ts
const queue: string[] = [];
export function showNotification(message: string) {
  queue.push(message);
}
export function hideNotification() {
  queue.length = 0;
}
export const notifications = {
  show: showNotification,
  hide: hideNotification,
} as const;
