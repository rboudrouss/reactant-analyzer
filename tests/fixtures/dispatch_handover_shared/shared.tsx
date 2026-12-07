import { useRef, useState } from "react";

function useFocusLater(run: (cb: () => void) => void) {
  const ref = useRef<HTMLInputElement>(null);
  run(() => {
    ref.current?.focus();
  });
  return ref;
}

export function First({ run }: { run: (cb: () => void) => void }) {
  const [a, setA] = useState(0);
  const ref = useFocusLater(run);
  return <input ref={ref} onFocus={() => setA(a + 1)} />;
}

export function Second({ run }: { run: (cb: () => void) => void }) {
  const [b, setB] = useState(0);
  const ref = useFocusLater(run);
  return <input ref={ref} onFocus={() => setB(b + 1)} />;
}
