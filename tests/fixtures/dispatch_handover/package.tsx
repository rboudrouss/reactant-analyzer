import { useRef, useState } from "react";
import { unknownLib } from "unknown-lib";

export function ToPackage() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLInputElement>(null);
  unknownLib(() => {
    ref.current?.focus();
  });
  return <input ref={ref} onFocus={() => setN(n + 1)} />;
}
