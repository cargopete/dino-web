"use client";

import { useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Agent, Model } from "@/lib/types";
import { IconClose } from "./Icons";

const INSTRUCTIONS_LIMIT = 32000;
const OPENING_LIMIT = 4000;

// `agent` null makes a new one.
type Props = {
  agent: Agent | null;
  models: Model[];
  onSaved: (agent: Agent) => void;
  onDeleted: (id: string) => void;
  onStart: (agent: Agent) => void;
  onClose: () => void;
};

export function AgentEditor({ agent, models, onSaved, onDeleted, onStart, onClose }: Props) {
  const { t } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
  // The saved agent once there is one, so a second save edits it instead of making another (#408).
  const [current, setCurrent] = useState(agent);
  // Set at once, where state would let a double click through before it re-renders.
  const busy = useRef(false);
  const [writing, setWriting] = useState(false);
  const [name, setName] = useState(agent?.name ?? "");
  const [avatar, setAvatar] = useState(agent?.avatar ?? "");
  const [description, setDescription] = useState(agent?.description ?? "");
  const [instructions, setInstructions] = useState(agent?.instructions ?? "");
  const [opening, setOpening] = useState(agent?.opening ?? "");
  const [model, setModel] = useState(agent?.default_model ?? "");
  const [web, setWeb] = useState(agent?.web_search ?? true);
  const [bgmamma, setBgmamma] = useState(agent?.bgmamma ?? false);
  const [note, setNote] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => {
    const d = dialog.current;
    if (d && !d.open) d.showModal();
  }, []);

  const save = async (andStart: boolean) => {
    if (busy.current) return;
    busy.current = true;
    setSaving(true);
    setNote(null);
    const fields = { name, avatar, description, instructions, opening, default_model: model, web_search: web, bgmamma };
    try {
      const saved = current ? await api.agents.update(current.id, fields) : await api.agents.create(fields);
      setCurrent(saved);
      onSaved(saved);
      if (andStart) {
        onStart(saved);
        dialog.current?.close();
      } else setNote(t.saved);
    } catch (e) {
      setNote(e instanceof ApiError && e.code === "too_long" ? (e as Error).message : t.notSaved);
    } finally {
      busy.current = false;
      setSaving(false);
    }
  };

  const writeOpening = async () => {
    setWriting(true);
    setNote(null);
    try {
      const { opening } = await api.agents.writeOpening({ name, instructions, model: model || undefined });
      setOpening(opening);
    } catch {
      setNote(t.agentOpeningFailed);
    } finally {
      setWriting(false);
    }
  };

  const remove = async () => {
    if (!current) return;
    setSaving(true);
    try {
      await api.agents.remove(current.id);
      onDeleted(current.id);
      dialog.current?.close();
    } catch {
      setNote(t.notSaved);
      setSaving(false);
    }
  };

  const field = "mt-1 w-full rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-base text-ink outline-none placeholder:text-faint focus:border-accent md:text-sm";
  const check = "flex items-start gap-2.5 text-sm text-ink";
  const button = "rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line";
  const named = name.trim().length > 0;

  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      onClick={(e) => e.target === dialog.current && dialog.current?.close()}
      aria-labelledby="agent-title"
      className="m-auto max-h-[calc(100dvh-2rem)] w-[calc(100%-2rem)] max-w-xl rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70"
    >
      <form
        className="flex flex-col gap-4 p-4 sm:p-5"
        onSubmit={(e) => {
          e.preventDefault();
          void save(false);
        }}
      >
        <div className="flex items-center justify-between gap-3">
          <h2 id="agent-title" className="kicker">
            {current ? t.agentEdit : t.agentNew}
          </h2>
          <button
            type="button"
            onClick={() => dialog.current?.close()}
            aria-label={t.close}
            className="-mr-1.5 grid size-8 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink"
          >
            <IconClose width={16} height={16} />
          </button>
        </div>
        <p className="text-sm text-muted">{t.agentLead}</p>
        <div className="flex gap-3">
          <label className="block w-20 shrink-0 text-sm text-muted">
            {t.agentAvatar}
            <input value={avatar} maxLength={8} placeholder="🦉" onChange={(e) => setAvatar(e.target.value)} className={`${field} text-center`} />
          </label>
          <label className="block min-w-0 flex-1 text-sm text-muted">
            {t.agentName}
            <input value={name} maxLength={80} required autoFocus={!agent} onChange={(e) => setName(e.target.value)} className={field} />
          </label>
        </div>
        <label className="block text-sm text-muted">
          {t.agentDescription}
          <input value={description} maxLength={300} placeholder={t.agentDescriptionEmpty} onChange={(e) => setDescription(e.target.value)} className={field} />
        </label>
        <label className="block text-sm text-muted">
          {t.agentInstructions}
          <textarea
            value={instructions}
            rows={10}
            maxLength={INSTRUCTIONS_LIMIT}
            placeholder={t.agentInstructionsEmpty}
            aria-describedby="agent-count"
            onChange={(e) => setInstructions(e.target.value)}
            className={`${field} min-h-48 resize-y leading-relaxed`}
          />
          <span id="agent-count" className={`label mt-1 block ${instructions.length >= INSTRUCTIONS_LIMIT ? "text-rust" : "text-faint"}`}>
            {t.agentCount(instructions.length, INSTRUCTIONS_LIMIT)}
          </span>
        </label>
        <label className="block text-sm text-muted">
          <span className="flex items-center justify-between gap-2">
            {t.agentOpening}
            <button
              type="button"
              onClick={() => void writeOpening()}
              disabled={writing || !name.trim() || !instructions.trim()}
              className="label normal-case tracking-normal text-accent hover:underline disabled:text-faint disabled:no-underline"
            >
              {writing ? t.agentOpeningWriting : t.agentOpeningWrite}
            </button>
          </span>
          <textarea
            value={opening}
            rows={2}
            maxLength={OPENING_LIMIT}
            placeholder={t.agentOpeningEmpty}
            onChange={(e) => setOpening(e.target.value)}
            className={`${field} resize-y leading-relaxed`}
          />
        </label>
        {models.length > 0 && (
          <label className="block text-sm text-muted">
            {t.agentModel}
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
          <input type="checkbox" checked={web} onChange={(e) => setWeb(e.target.checked)} className="mt-0.5 accent-accent" />
          <span>
            {t.agentWeb}
            <span className="block text-xs text-faint">{t.agentWebLead}</span>
          </span>
        </label>
        <label className={check}>
          <input type="checkbox" checked={bgmamma} onChange={(e) => setBgmamma(e.target.checked)} className="mt-0.5 accent-accent" />
          <span>
            {t.agentBgmamma}
            <span className="block text-xs text-faint">{t.agentBgmammaLead}</span>
          </span>
        </label>
        <div className="flex flex-wrap items-center gap-2">
          {current &&
            (confirming ? (
              <>
                <span className="label text-rust">{t.agentDeleteAsk}</span>
                <button type="button" onClick={() => void remove()} disabled={saving} className={`${button} text-rust`}>
                  {t.delete}
                </button>
                <button type="button" onClick={() => setConfirming(false)} className={button}>
                  {t.cancel}
                </button>
              </>
            ) : (
              <button type="button" onClick={() => setConfirming(true)} className={button}>
                {t.delete}
              </button>
            ))}
          <span className="mr-auto" />
          {note && (
            <span role="status" className="label text-faint">
              {note}
            </span>
          )}
          <button type="submit" disabled={saving || !named} className={button}>
            {t.save}
          </button>
          <button
            type="button"
            onClick={() => void save(true)}
            disabled={saving || !named}
            className="rounded-[6px] border border-accent px-3 py-1.5 text-sm text-accent transition hover:bg-accent hover:text-bg disabled:border-line disabled:text-faint"
          >
            {t.agentChat}
          </button>
        </div>
      </form>
    </dialog>
  );
}
