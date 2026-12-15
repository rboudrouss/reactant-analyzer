// oracle: react=converges
// An object two calls store in a state is React's to keep, not unseen code's:
// what it spreads holds its own members and no other.
import { useCallback, useEffect, useState } from "react";

export function App() {
  const [position, setPosition] = useState({ x: 0, y: 0 });
  const follow = useCallback(() => {}, []);
  const move = (y: number) => setPosition({ x: 0, y });
  const mouse = { follow, ...position };
  useEffect(() => {
    move(1);
    move(2);
  }, [mouse.follow]);
  return <div>{mouse.x}</div>;
}
