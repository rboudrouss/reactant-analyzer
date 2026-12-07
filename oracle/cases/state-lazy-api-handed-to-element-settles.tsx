// oracle: react=converges
// #471's twin: the "stable API in state" idiom. The slot's object is read
// in the render and its closure handed to a host element, which runs it on
// a click only.
import { useState } from "react";

export function App() {
  const [open, setOpen] = useState(false);
  const [api] = useState(() => ({ open: () => setOpen(true) }));
  return <button onClick={api.open}>{String(open)}</button>;
}
