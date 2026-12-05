// oracle: react=converges
// #452. A write under a key no constant spells may store a function of the
// program under any name, `filter` included; the child's `xs.filter(f)` off
// a prop still runs the array builtin, whose callback writes nothing.
import { useMemo, useState } from "react";

const registry: Record<string, () => number> = {};
export function register(key: string, f: () => number) {
  registry[key] = f;
}

function Child({ xs, onPick }: { xs: number[]; onPick: (x: number) => void }) {
  const kept = useMemo(() => xs.filter((x) => x > 0), [xs]);
  return <button onClick={() => onPick(kept[0])}>{kept.length}</button>;
}

export function App() {
  const [n, setN] = useState(0);
  return <Child xs={[n]} onPick={(x) => setN(x)} />;
}
