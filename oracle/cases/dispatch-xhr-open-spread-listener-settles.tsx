// oracle: react=converges
// #428: `open()` on a receiver the analysis does not know may be the
// document's, whose `readystatechange` fires at the document. A spread's
// handlers on a host element hear what fires at an element, and at the
// document only `onSelect`'s `selectionchange`: no `readystatechange`
// reaches the box's handler, and the render settles.
import { useEffect, useState } from "react";

function Box(props: Record<string, unknown>) {
  return <div {...props} />;
}

export function App({ make = () => new window.XMLHttpRequest() }) {
  const [n, setN] = useState(0);
  useEffect(() => {
    make().open("GET", "http://localhost/x");
  });
  return <Box onReadyStateChange={() => setN(n + 1)}>{n}</Box>;
}
