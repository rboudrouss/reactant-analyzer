// oracle: react=loop
// #451. A module object holding a package's hook: `api.useThing()` runs the
// package's code, not the program's `useThing`, which returns a constant.
// The stand-in package's `useFresh` returns a new object at every call.
import { useEffect, useState } from "react";
import { useFresh } from "ext";

function useThing() {
  return 0;
}

const api = { useThing: useFresh };

export function App() {
  const [n, setN] = useState(0);
  const v = api.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <div>{n + useThing()}</div>;
}
