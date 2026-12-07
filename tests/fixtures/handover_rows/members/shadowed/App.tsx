import { useState } from 'react';
import { runNow as ext } from 'ext';

// A parameter shadows the package import: the callee is the parent's closure,
// which the analysis runs where `Child` renders (#492). The placed Warning of
// that render, no hand-over.
function Child({ ext, setS, s }: { ext: (f: () => void) => void; setS: (n: number) => void; s: number }) {
  ext(() => setS(s + 1));
  return null;
}
export function App() {
  const [s, setS] = useState(0);
  return <div>{s}<Child ext={(f) => f()} setS={setS} s={s} /></div>;
}
