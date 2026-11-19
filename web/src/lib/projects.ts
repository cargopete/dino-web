"use client";

import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { ProjectSummary } from "./types";

const summary = (p: ProjectSummary & { owner?: { name: string } }): ProjectSummary => ({
  id: p.id,
  name: p.name,
  updated_at: p.updated_at,
  description: p.description,
  default_model: p.default_model,
  web_search: p.web_search,
  strict_grounding: p.strict_grounding,
  starters: p.starters,
  role: p.role,
  shared_by: p.role && p.role !== "owner" ? (p.owner?.name ?? p.shared_by) : null,
});

export function useProjects() {
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    api.projects.list().then(setProjects, () => setFailed(true));
  }, []);

  const create = useCallback(async (name: string) => {
    const project = await api.projects.create(name);
    setProjects((ps) => [summary(project), ...ps]);
    return project;
  }, []);

  const changed = useCallback((project: ProjectSummary) => {
    setProjects((ps) => ps.map((p) => (p.id === project.id ? summary(project) : p)));
  }, []);

  const removed = useCallback((id: string) => {
    setProjects((ps) => ps.filter((p) => p.id !== id));
  }, []);

  return { projects, failed, create, changed, removed };
}

export type Projects = ReturnType<typeof useProjects>;
