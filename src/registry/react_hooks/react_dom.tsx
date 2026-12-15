// The hooks of react-dom 19.3.1; see react.tsx.
import { useActionState } from "react";

// The former name of useActionState.
export function useFormState(action, initialState) {
  return useActionState(action, initialState);
}

// useHostTransitionStatus l.9428 reads the pending submission of the parent
// <form>, which a submission changes.
export function useFormStatus() {
  return __react_formStatus();
}
