import { useRef, useState } from "react";

export function ToProgram({ run }: { run: (cb: () => void) => void }) {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLInputElement>(null);
  run(() => {
    ref.current?.focus();
  });
  return <input ref={ref} onFocus={() => setN(n + 1)} />;
}
