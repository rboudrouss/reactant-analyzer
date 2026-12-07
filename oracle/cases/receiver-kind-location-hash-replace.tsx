// oracle: react=converges
// oracle: default=fp
// #475: `location.replace(url)` navigates (HTML Standard, "the Location
// object"), and the analysis claims the `navigate` listener runs after every
// render. jsdom implements no Navigation API: a fragment navigation fires no
// `navigate` event there, so React settles in the oracle. The claim stays:
// in a browser with the Navigation API the listener runs.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    window.location.replace(`#${n}`);
  });
  return <div>{n}</div>;
}
