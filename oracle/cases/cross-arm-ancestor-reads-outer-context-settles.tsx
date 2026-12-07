// oracle: react=converges
// #483: the page above the parent reads a context provided above it, which
// the parent's write does not move; the child's effect depends only on its
// own state: nothing remounts it and nothing re-runs it.
import { createContext, useContext, useEffect, useState } from "react";

const Theme = createContext("light");

function Child({ onAdd }: { onAdd: (f: (n: number) => number) => void }) {
  const [t, setT] = useState(0);
  useEffect(() => {
    onAdd((n) => n + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

function Parent() {
  const [n, setN] = useState(0);
  return (
    <div>
      {n}
      <Child onAdd={setN} />
    </div>
  );
}

function Page() {
  const theme = useContext(Theme);
  return (
    <main className={theme}>
      <Parent />
    </main>
  );
}

export function App() {
  return (
    <Theme.Provider value="dark">
      <Page />
    </Theme.Provider>
  );
}
