// oracle: react=loop
// oracle: default=tp
// #529: `var f;` leaves the function as it is, and `var g = …` replaces it
// where the `var` stands.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  var f;
  var g = () => {
    f();
  };
  useEffect(() => {
    g();
  }, [n]);
  return <i>{n}</i>;
  function f() {
    setN(n + 1);
  }
  function g() {}
}
