import { useEffect, useState } from "react";
import { useRouter } from "next/router";

const EXAMPLES: Record<string, () => null> = { BasicAppShell: () => null };

function Other({ name }: { name: string }) {
  const [d, setD] = useState(0);
  useEffect(() => {
    const on = () => setD((k) => k + 1);
    window.addEventListener(`form:${name}:reset`, on);
    return () => window.removeEventListener(`form:${name}:reset`, on);
  }, [name]);
  return <i>{d}</i>;
}

export function AppShellPage() {
  const router = useRouter();
  const exampleId = router.query.e as string;
  useEffect(() => {
    if (exampleId && !(exampleId in EXAMPLES)) {
      router.replace("/app-shell?e=BasicAppShell");
    }
  }, [exampleId]);
  return (
    <div>
      {exampleId}
      <Other name={exampleId} />
    </div>
  );
}
