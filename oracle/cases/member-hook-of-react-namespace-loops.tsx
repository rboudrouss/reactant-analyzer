// oracle: react=loop
// #434's neighbour. `R.useState` and `R.useEffect` through React's namespace
// stay React's hooks.
import * as R from "react";

export function App() {
  const [n, setN] = R.useState(0);
  R.useEffect(() => {
    setN(n + 1);
  }, [n]);
  return <div>{n}</div>;
}
