// oracle: react=converges
// #496: `useActionState`'s state is a slot React holds, so an effect on a
// member of it runs when an action changes it, not at any render.
import { startTransition, useActionState, useEffect, useState } from "react";

const login = async () => ({ status: "success" });

export function App() {
  const [state, formAction] = useActionState(login, { status: "idle" });
  const [done, setDone] = useState(0);
  useEffect(() => {
    startTransition(() => formAction());
  }, [formAction]);
  useEffect(() => {
    if (state.status === "success") setDone((c) => c + 1);
  }, [state.status]);
  return <i>{done}</i>;
}
