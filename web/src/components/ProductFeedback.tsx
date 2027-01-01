"use client";

import { useEffect, useRef, useState } from "react";
import { api, ApiError } from "@/lib/api";

export function ProductFeedback({ chatId, onClose, onSent }: { chatId: string | null; onClose: () => void; onSent: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [message, setMessage] = useState("");
  const [attach, setAttach] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { dialog.current?.showModal(); }, []);
  const submit = async () => {
    if (sending || !message.trim() || Array.from(message.trim()).length > 4000) return;
    setSending(true);
    setError("");
    try {
      await api.productFeedback({ message: message.trim(), chat_id: chatId, page: window.location.pathname, app_version: process.env.NEXT_PUBLIC_VERSION || "unknown", attach_chat: !!chatId && attach });
      onSent();
    } catch (e) {
      setError(e instanceof ApiError && e.status === 429 ? "Изпратихте твърде много съобщения. Опитайте след час." : "Не успяхме да изпратим съобщението. Опитайте отново.");
    } finally { setSending(false); }
  };
  return (
    <dialog ref={dialog} onClose={onClose} aria-labelledby="feedback-title" className="m-auto w-[calc(100%-2rem)] max-w-lg rounded-xl border border-line-hi bg-elev p-5 text-ink shadow-lg backdrop:bg-bg/70">
      <form className="flex flex-col gap-4" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
        <h2 id="feedback-title" className="text-lg font-medium">Нещо не е както трябва?</h2>
        <label htmlFor="feedback-message">Опишете какво не е наред или какво бихте искали да е различно</label>
        <textarea id="feedback-message" autoFocus required rows={5} value={message} onChange={(e) => setMessage(e.target.value)} aria-describedby="feedback-limit" className="w-full rounded-md border border-line-hi bg-bg p-3 text-ink focus:outline-2 focus:outline-accent" />
        <p id="feedback-limit" className="text-sm">{Array.from(message.trim()).length}/4000</p>
        <label className="flex items-center gap-2"><input type="checkbox" checked={attach} disabled={!chatId || sending} onChange={(e) => setAttach(e.target.checked)} />Прикачи този разговор</label>
        {error && <p role="alert">{error}</p>}
        <div className="flex justify-end gap-3">
          <button type="button" onClick={() => dialog.current?.close()} className="rounded-md border border-line-hi px-4 py-2">Отказ</button>
          <button type="submit" disabled={sending || !message.trim() || Array.from(message.trim()).length > 4000} className="rounded-md border border-line-hi bg-bg px-4 py-2 disabled:opacity-50">{sending ? "Изпращане…" : "Изпрати"}</button>
        </div>
      </form>
    </dialog>
  );
}
