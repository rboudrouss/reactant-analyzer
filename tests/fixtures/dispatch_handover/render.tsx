import { useRef, useState } from "react";

export function InRender() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLInputElement>(null);
  ref.current?.focus();
  return <input ref={ref} onFocus={() => setN(n + 1)} />;
}
