import { useRef } from "react";
import { later } from "some-scheduler";

export function useOpener() {
  const ref = useRef<HTMLButtonElement>(null);
  later(() => ref.current?.click());
  return ref;
}
