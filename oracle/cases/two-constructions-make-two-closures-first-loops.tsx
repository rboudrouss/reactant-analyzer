// oracle: react=loop
// #553: the closure a constructor makes is one per instance.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  class Handle {
    run: () => void;
    constructor(f: () => void) { this.run = () => { f(); }; }
  }
  const a = new Handle(inc);
  const b = new Handle(nop);
  useEffect(() => { a.run(); });
  return <i>{n}</i>;
}
