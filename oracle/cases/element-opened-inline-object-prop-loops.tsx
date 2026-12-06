// oracle: react=loop
// oracle: known=fn #465
// #472: an object literal handed to a component the analysis runs is that
// component's input, as a name bound to it and a function literal there are.
// `Opener` opens the element instead (`props.children.props`) and calls the
// closure while it renders: #465's limit, which the named form and a function
// literal prop already had; the inline object no longer reads as handed to
// unknown code.
import { useState } from "react";

function Button({ api }: { api: { onPress: () => void } }) {
  return <button onClick={api.onPress}>x</button>;
}
function Opener(props: any) {
  props.children.props.api.onPress();
  return <div>{props.children}</div>;
}

export function App() {
  const [d, setD] = useState(0);
  return (
    <>
      <Opener>
        <Button api={{ onPress: () => setD(Math.random()) }} />
      </Opener>
      {d}
    </>
  );
}
