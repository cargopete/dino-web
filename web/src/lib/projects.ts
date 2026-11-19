"use client";

import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { ProjectSummary } from "./types";

const summary = ({ id, name, updated_at, description, default_model, web_search, strict_grounding, starters }: ProjectSummary): ProjectSummary => ({
  id,
  name,
  updated_at,
  description,
  default_model,
  web_search,
  strict_grounding,
  starters,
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
