// @file App.tsx
// oracle: react=loop
// oracle: known=fn #448
// #448: the module object's `show()` calls a function of its file that
// dispatches `notify`: the walk does not follow a call of a module function
// from a method's body, so the dispatch is not seen there.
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
function fire() {
  window.dispatchEvent(new window.CustomEvent("notify"));
}

function createStore() {
  return {
    show(message: string) {
      fire();
    },
  };
}

export const notifications = createStore();
