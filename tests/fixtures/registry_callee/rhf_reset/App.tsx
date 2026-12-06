import { useEffect, useState } from "react";
import { useForm } from "react-hook-form";

export function App({ open }: { open: boolean }) {
  const form = useForm();
  const [n, setN] = useState(0);
  useEffect(() => {
    if (!open) form.reset();
  });
  return <form onReset={() => setN(n + 1)}>{n}</form>;
}
