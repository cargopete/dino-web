"use client";

import { useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { MemoryMode, Model, Project } from "@/lib/types";

const DESCRIPTION_LIMIT = 300;
const MEMORY_LIMIT = 4000;

type Props = {
  project: Project;
  models: Model[];
  onSaved: (project: Project) => void;
};

export function ProjectSettings({ project, models, onSaved }: Props) {
  const { t } = useI18n();
  const [description, setDescription] = useState(project.description);
  const [model, setModel] = useState(project.default_model ?? "");
  const [web, setWeb] = useState(project.web_search);
  const [strict, setStrict] = useState(project.strict_grounding);
  const [starters, setStarters] = useState(project.starters.join("\n"));
  const [memory, setMemory] = useState(project.memory);
  const [memoryMode, setMemoryMode] = useState<MemoryMode>(project.memory_mode);
  const [note, setNote] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const changed =
    description !== project.description ||
    model !== (project.default_model ?? "") ||
    web !== project.web_search ||
    strict !== project.strict_grounding ||
    starters !== project.starters.join("\n") ||
    memory !== project.memory ||
    memoryMode !== project.memory_mode;

  const save = async () => {
    setSaving(true);
    setNote(null);
    try {
      const next = await api.projects.update(project.id, {
        description,
        default_model: model,
        web_search: web,
        strict_grounding: strict,
        starters: starters.split("\n"),
        memory,
        memory_mode: memoryMode,
      });
      onSaved(next);
      setStarters(next.starters.join("\n"));
      setDescription(next.description);
      setMemory(next.memory);
      setNote(t.saved);
    } catch (e) {
      setNote(e instanceof ApiError && e.code === "too_long" ? (e as Error).message : t.notSaved);
    } finally {
      setSaving(false);
    }
  };

  const field = "mt-1 w-full rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-sm text-ink outline-none placeholder:text-faint focus:border-accent";
  const check = "flex items-start gap-2.5 text-sm text-ink";

  return (
    <section aria-labelledby="project-settings">
      <h2 id="project-settings" className="kicker">
        {t.projectSettings}
      </h2>
      <div className="mt-3 flex flex-col gap-4">
        <label className="block text-sm text-muted">
          {t.projectDescription}
          <input
            value={description}
            maxLength={DESCRIPTION_LIMIT}
            placeholder={t.projectDescriptionEmpty}
            onChange={(e) => setDescription(e.target.value)}
            className={field}
          />
        </label>
        {models.length > 0 && (
          <label className="block text-sm text-muted">
            {t.projectModel}
            <select value={model} onChange={(e) => setModel(e.target.value)} className={field}>
              <option value="">{t.projectModelAny}</option>
              {models.map((m) => (
                <option key={m.key} value={m.key}>
                  {m.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <label className={check}>
          <input type="checkbox" checked={web && !strict} disabled={strict} onChange={(e) => setWeb(e.target.checked)} className="mt-0.5 accent-accent" />
          <span>
            {t.projectWeb}
            <span className="block text-xs text-faint">{t.projectWebLead}</span>
          </span>
        </label>
        <label className={check}>
          <input type="checkbox" checked={strict} onChange={(e) => setStrict(e.target.checked)} className="mt-0.5 accent-accent" />
          <span>
            {t.projectStrict}
            <span className="block text-xs text-faint">{t.projectStrictLead}</span>
          </span>
        </label>
        <label className="block text-sm text-muted">
          {t.projectStarters}
          <textarea
            value={starters}
            rows={3}
            placeholder={t.projectStartersEmpty}
            onChange={(e) => setStarters(e.target.value)}
            className={`${field} resize-y leading-relaxed`}
          />
        </label>
        <label className="block text-sm text-muted">
          {t.projectMemory}
          <textarea
            value={memory}
            rows={3}
            maxLength={MEMORY_LIMIT}
            placeholder={t.projectMemoryEmpty}
            onChange={(e) => setMemory(e.target.value)}
            className={`${field} resize-y leading-relaxed`}
          />
        </label>
        <label className="block text-sm text-muted">
          {t.projectMemoryMode}
          <select value={memoryMode} onChange={(e) => setMemoryMode(e.target.value as MemoryMode)} className={field}>
            <option value="default">{t.projectMemoryDefault}</option>
            <option value="project_only">{t.projectMemoryOnly}</option>
          </select>
        </label>
        <div className="flex flex-wrap items-center justify-end gap-2">
          {note && (
            <span role="status" className="label mr-auto text-faint">
              {note}
            </span>
          )}
          <button
            type="button"
            onClick={() => void save()}
            disabled={saving || !changed}
            className="rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line"
          >
            {t.save}
          </button>
        </div>
      </div>
    </section>
  );
}
