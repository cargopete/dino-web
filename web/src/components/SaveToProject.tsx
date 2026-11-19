"use client";

import { useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { IconAddSquare } from "./Icons";

// Keeps a reply as a project source: the documents it made, or else its text.
export function SaveToProject({ project, messageId }: { project: string; messageId: string }) {
  const { t } = useI18n();
  const [state, setState] = useState<"idle" | "saving" | "saved">("idle");
  const [failed, setFailed] = useState<string | null>(null);

  const save = async () => {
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

  return (
    <>
      <button
        type="button"
        onClick={() => void save()}
        disabled={state !== "idle"}
        title={t.saveToProject}
        className="label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink disabled:hover:text-faint"
      >
        <IconAddSquare width={13} height={13} />
        {state === "saved" ? t.savedToProject : t.saveToProject}
      </button>
      {failed && (
        <span role="alert" className="label text-rust">
          {failed}
        </span>
      )}
    </>
  );
}
