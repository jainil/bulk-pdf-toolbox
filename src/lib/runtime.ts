import { createContext, useContext } from "react";
import type { RuntimeInfo } from "./types";

/** The bundled runtime's status, checked once by App for every tool. */
export const RuntimeContext = createContext<RuntimeInfo | null>(null);

export const useRuntime = () => useContext(RuntimeContext);
