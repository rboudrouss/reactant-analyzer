// oracle: react=converges
// oracle: default=tn
// #475: the `hostname` of a `URL` the realm's constructor builds is a string
// (URL Standard §6.1, a `USVString` getter), whose `replace` navigates
// nowhere.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    document.title = new URL("https://www.example.com/a").hostname.replace("www.", "");
  });
  return <div>{n}</div>;
}
