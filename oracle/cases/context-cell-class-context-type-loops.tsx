// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #28: a class reads the context through `static contextType`: the context
// object is read as a value, so it is not read through a cell, and the
// provider's value keeps today's reading. The class calls the closure after
// every update.
import { Component, createContext, useState } from "react";

const Ctx = createContext<{ bump: () => void }>({ bump: () => {} });

class Consumer extends Component {
  static contextType = Ctx;
  componentDidMount() {
    (this.context as { bump: () => void }).bump();
  }
  componentDidUpdate() {
    (this.context as { bump: () => void }).bump();
  }
  render() {
    return null;
  }
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ bump: () => setN(n + 1) }}>
      <Consumer />
      <p>{n}</p>
    </Ctx.Provider>
  );
}
