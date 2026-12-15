// oracle: react=loop
// The writer travels in an object a context provides; a consumer's effect on
// the value calls it (#508).
import { createContext, useContext, useEffect } from "react";
import useSWR from "swr";

const Api = createContext<any>(null);

function Consumer() {
  const api = useContext(Api);
  useEffect(() => {
    api.save({ t: Math.random() }, false);
  }, [api.data]);
  return null;
}

export function App() {
  const { data, mutate } = useSWR("/k", null);
  return (
    <Api.Provider value={{ data, save: mutate }}>
      <Consumer />
    </Api.Provider>
  );
}
