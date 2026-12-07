// One setter handed to a package's code first in the source, then to the
// program's: the slot's one row is the program's, at its site, whatever level
// the option shows it at.
import { useState } from "react";
import { register } from "some-pkg";

declare function local(x: unknown): void;

export function BothSites() {
  const [n, setN] = useState(0);
  register(setN);
  local(setN);
  return <div>{n}</div>;
}
