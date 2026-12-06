import { useEffect, useState } from "react";

export function App({ url }: { url: string }) {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    window.location.replace(url);
  });
  return <i>{n}</i>;
}
