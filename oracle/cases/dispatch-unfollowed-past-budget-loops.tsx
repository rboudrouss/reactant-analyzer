// oracle: react=loop
// oracle: known=fn #448
// #448: the effect reaches a `click()` through a chain of calls longer than
// the inlining budget. The walk does not follow the call past the budget:
// what it may run dispatches what the program's code dispatches, a click,
// which runs the button's `onClick`, counting the state up at every run of
// an effect with no deps.
import { useEffect, useRef, useState } from "react";

function d1(el: HTMLElement) { d2(el); }
function d2(el: HTMLElement) { d3(el); }
function d3(el: HTMLElement) { d4(el); }
function d4(el: HTMLElement) { d5(el); }
function d5(el: HTMLElement) { d6(el); }
function d6(el: HTMLElement) { d7(el); }
function d7(el: HTMLElement) { d8(el); }
function d8(el: HTMLElement) { d9(el); }
function d9(el: HTMLElement) { d10(el); }
function d10(el: HTMLElement) { d11(el); }
function d11(el: HTMLElement) { d12(el); }
function d12(el: HTMLElement) { el.click(); }

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (ref.current) d1(ref.current);
  });
  return (
    <button ref={ref} onClick={() => setN(n + 1)}>
      {n}
    </button>
  );
}
