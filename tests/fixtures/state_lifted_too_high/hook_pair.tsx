import { useState } from "react";
function useCopy() { const [copied, setCopied] = useState(false); return [copied, () => setCopied(true)] as const; }
function Item({ on, go }: any) { return <button onClick={go}>{on ? "y" : "n"}</button>; }
function Other() { return <b>o</b>; }
export function App() {
  const [copied, copy] = useCopy();
  return <div><Item on={copied} go={copy} /><Other /><Other /><Other /></div>;
}
