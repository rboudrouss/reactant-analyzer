// @file App.tsx
// oracle: react=converges
// #422: an imported module object a program factory made, whose `show()`
// pushes to an array of its own file. The call runs that body, which fires
// no event: it is no dialog's `show()`, and the field's `onFocus` never runs.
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

function createStore() {
  return {
    show(message: string) {
      queue.push(message);
    },
  };
}

export const notifications = createStore();
