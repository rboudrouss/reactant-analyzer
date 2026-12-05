// oracle: react=converges
// #452's first fix ran the closures an unplaced receiver's member may be at
// `scored.filter(…)`: the parent's setter, handed to the child for a click,
// read as called in the memo. Every receiver here is an array.
import { useMemo, useState } from "react";

function IconPicker({
  onChange,
  icons,
  selected,
}: {
  onChange: (k: string) => void;
  icons: Record<string, number>;
  selected: string;
}) {
  const keys = useMemo(() => {
    const scored = Object.keys(icons).map((k) => ({ k, score: k.length }));
    return scored
      .filter(({ score }) => score > 0)
      .sort((a, b) => b.score - a.score)
      .map(({ k }) => k);
  }, [icons]);
  return <button onClick={() => onChange(keys[0])}>{selected}</button>;
}

const ICONS = { a: 1, bb: 2 };

export function App() {
  const [v, setV] = useState("");
  return <IconPicker icons={ICONS} selected={v} onChange={(k) => setV(k)} />;
}
