import { useState } from "react";
import { useOpener } from "./useOpener";

function Alpha() {
  const ref = useOpener();
  return <button ref={ref}>a</button>;
}

function Beta() {
  const ref = useOpener();
  return <button ref={ref}>b</button>;
}

export function Parent() {
  const [n, setN] = useState(0);
  return (
    <div onClick={() => setN(n + 1)}>
      <Alpha />
      <Beta />
    </div>
  );
}
