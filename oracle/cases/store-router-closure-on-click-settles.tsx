// oracle: react=converges
// The parent's navigating closure is handed to a child that runs it from a
// click only: no user input, no navigation.
import { MemoryRouter, useLocation, useNavigate } from "react-router";

function Child({ flip }: any) {
  return <button onClick={() => flip()}>flip</button>;
}

function Page() {
  const location = useLocation();
  const go = useNavigate();
  const flip = () => go(location.pathname === "/on" ? "/off" : "/on");
  return <Child flip={flip} />;
}

export function App() {
  return (
    <MemoryRouter>
      <Page />
    </MemoryRouter>
  );
}
