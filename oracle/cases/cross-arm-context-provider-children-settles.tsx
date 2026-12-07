// oracle: react=converges
// #483 (dub's `useKeyboardShortcut`): the consumer's effect registers itself
// in the provider's state through the context. The provider renders
// `children`, an element it does not build, and the deps are the consumer's
// own state and a literal: the provider's re-render re-renders the consumer
// through the context, but moves no dep.
import { createContext, useContext, useEffect, useState } from "react";

type L = { id: string; key: string; enabled?: boolean };

const Ctx = createContext<{ listeners: L[]; setListeners: (f: (p: L[]) => L[]) => void }>({
  listeners: [],
  setListeners: () => {},
});

function Provider({ children }: { children: any }) {
  const [listeners, setListeners] = useState<L[]>([]);
  return <Ctx.Provider value={{ listeners, setListeners }}>{children}</Ctx.Provider>;
}

function useShortcut(key: string, options: { enabled?: boolean } = {}) {
  const { listeners, setListeners } = useContext(Ctx);
  useEffect(() => {
    setListeners((prev) => [...prev.filter((l) => l.id !== key), { id: key, key, ...options }]);
    return () => setListeners((prev) => prev.filter((l) => l.id !== key));
  }, [JSON.stringify(key), options.enabled]);
  return listeners.length;
}

function Consumer() {
  const [open, setOpen] = useState(false);
  const n = useShortcut("k", { enabled: open });
  return <button onClick={() => setOpen(!open)}>{n}</button>;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
