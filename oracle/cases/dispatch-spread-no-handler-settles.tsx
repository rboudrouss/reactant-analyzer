// oracle: react=converges
// #430: a spread whose object holds no `on*` member: React calls no member
// of it (`describe` is no event prop, React DOM only warns about it), so the
// effect's `click()` runs no write. The spread's members the heap places are
// read one by one: only `on*` ones are listeners.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  const props = { title: "t", describe: () => setN(n + 1) };
  useEffect(() => {
    ref.current?.click();
  });
  return (
    <button ref={ref} type="button" {...props}>
      {n}
    </button>
  );
}
