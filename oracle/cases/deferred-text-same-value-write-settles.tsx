// oracle: react=converges
// oracle: default=tn
import { useDeferredValue, useEffect, useState } from "react";
export function App() {
  const [text, setText] = useState("");
  const [page, setPage] = useState(3);
  const query = useDeferredValue(text);
  useEffect(() => {
    setPage(0);
  }, [query]);
  return (
    <input value={text} data-page={page} onChange={(e) => setText(e.target.value)} />
  );
}
