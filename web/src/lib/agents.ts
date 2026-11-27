"use client";

import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { Agent } from "./types";

export function useAgents() {
  const [agents, setAgents] = useState<Agent[]>([]);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    api.agents.list().then(setAgents, () => setFailed(true));
  }, []);

  const saved = useCallback((agent: Agent) => {
    setAgents((as) => [agent, ...as.filter((a) => a.id !== agent.id)]);
  }, []);

  const removed = useCallback((id: string) => {
    setAgents((as) => as.filter((a) => a.id !== id));
  }, []);

  return { agents, failed, saved, removed };
}
