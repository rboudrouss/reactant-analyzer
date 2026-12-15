// oracle: react=loop
// #508's program: each child's mount navigates through a closure its parent
// built, which flips `on`, which mounts the other child.
import { useEffect } from "react";
import { MemoryRouter, useLocation, useNavigate } from "react-router";

function A({ flip }: any) {
  useEffect(() => {
    flip();
  }, []);
  return <i />;
}

function B({ flip }: any) {
  useEffect(() => {
    flip();
  }, []);
  return <b />;
}

function Page() {
  const location = useLocation();
  const go = useNavigate();
  const on = location.pathname === "/on";
  const flip = () => go(on ? "/off" : "/on");
  return <main>{on ? <A flip={flip} /> : <B flip={flip} />}</main>;
}

export function App() {
  return (
    <MemoryRouter>
      <Page />
    </MemoryRouter>
  );
}
