// oracle: react=converges
// oracle: default=fp
// #475: the helper's receiver is its parameter, and the effect hands it the
// window's `Location`: the kind of a parameter is what its callers pass, so
// its `replace` navigates and the claim that the `navigate` listener runs
// after every render stays. jsdom implements no Navigation API, so React
// settles in the oracle; a browser with it runs the listener.
import { useEffect, useState } from "react";

function go(x: any, hash: string) {
  x.replace(hash);
}

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    go(window.location, `#${n}`);
  });
  return <div>{n}</div>;
}
