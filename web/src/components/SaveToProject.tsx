"use client";

import { useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

// Keeps a reply as a project source: the documents it made, or else its text.
export function useSaveToProject(project: string | null, messageId: string) {
  const { t } = useI18n();
  const [state, setState] = useState<"idle" | "saving" | "saved">("idle");
  const [failed, setFailed] = useState<string | null>(null);

  const save = async () => {
    if (!project) return;
    setState("saving");
    setFailed(null);
    try {
      await api.projects.saveAnswer(project, messageId);
      setState("saved");
    } catch (e) {
      setState("idle");
      setFailed((e instanceof ApiError && e.code && t.projectFileErrors[e.code]) || (e as Error).message);
    }
  };

  return { state, failed, save };
}
