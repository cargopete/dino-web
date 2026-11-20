"use client";

import type { RefObject } from "react";
import { useI18n } from "@/lib/i18n";
import type { Turn } from "@/lib/thread";
import { IconChevron, IconDownload, IconMore } from "./Icons";
import { MENU_ITEM, Menu } from "./Menu";
import { usePdf } from "./SaveAsPdf";
import { saveMarkdown, saveWord } from "./SaveAsWord";
import { useSaveToProject } from "./SaveToProject";

type Props = {
  turn: Turn;
  article: RefObject<HTMLElement | null>;
  ghost?: boolean;
  project?: string | null;
  // The format the question asked for, offered as its own button.
  offer: "pdf" | "docx" | null;
  onOpenDocument?: (turn: Turn) => void;
  onBranch?: (replyId: string) => void;
};

const QUIET = "label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink";
const HALF = "inline-flex h-full items-center gap-1.5 text-accent transition hover:bg-accent hover:text-bg disabled:opacity-60";

const pick = (close: () => void, action: () => void) => () => {
  close();
  action();
};

// One Save-as menu, and the rarer actions and the cost behind the ⋯.
export function ReplyActions({ turn, article, ghost, project, offer, onOpenDocument, onBranch }: Props) {
  const { t } = useI18n();
  const pdf = usePdf(turn, article, ghost);
  const kept = useSaveToProject(project && !ghost ? project : null, turn.messageId!);
  const text = turn.parts.some((p) => p.kind === "text" && p.text.trim());
  const cost = turn.cost && (turn.cost.cap != null ? t.researchCost(turn.cost.usd, turn.cost.cap, turn.cost.billed) : t.replyCost(turn.cost.usd, turn.cost.billed));
  const open = text ? onOpenDocument : undefined;
  const keep = !!project && !ghost;
  const more = open || onBranch || keep;

  const formats = (close: () => void) => (
    <>
      {offer !== "pdf" && (
        <button type="button" role="menuitem" disabled={pdf.busy} onClick={pick(close, () => void pdf.save())} className={MENU_ITEM}>
          {t.saveAsPdf}
        </button>
      )}
      {text && offer !== "docx" && (
        <button type="button" role="menuitem" onClick={pick(close, () => saveWord(turn, t))} className={MENU_ITEM}>
          {t.saveAsWord}
        </button>
      )}
      {text && (
        <button type="button" role="menuitem" onClick={pick(close, () => saveMarkdown(turn, t))} className={MENU_ITEM}>
          {t.saveAsMarkdown}
        </button>
      )}
    </>
  );

  return (
    <div className="mt-3 flex min-h-10 flex-wrap items-center gap-x-4 gap-y-1">
      {offer ? (
        // The asked-for format, with the others behind its arrow: one control, not two.
        <div className="inline-flex items-stretch rounded-[6px] border border-accent text-sm">
          <button
            type="button"
            disabled={offer === "pdf" && pdf.busy}
            onClick={() => (offer === "pdf" ? void pdf.save() : saveWord(turn, t))}
            className={`${HALF} rounded-l-[5px] px-3 py-1`}
          >
            <IconDownload width={13} height={13} />
            {offer === "pdf" ? (pdf.busy ? t.makingPdf : t.saveAsPdf) : t.saveAsWord}
          </button>
          <Menu label={t.otherFormats} className={`${HALF} rounded-r-[5px] border-l border-accent px-1.5`} trigger={<IconChevron width={14} height={14} className="rotate-90" />}>
            {formats}
          </Menu>
        </div>
      ) : (
        <Menu
          label={t.saveAs}
          className={QUIET}
          trigger={
            <>
              <IconDownload width={13} height={13} />
              {pdf.busy ? t.makingPdf : t.saveAs}
            </>
          }
        >
          {formats}
        </Menu>
      )}
      {more ? (
        <Menu label={t.replyOptions} className="grid size-8 place-items-center rounded-[6px] text-faint transition-colors hover:bg-inset hover:text-ink" trigger={<IconMore width={16} height={16} />}>
          {(close) => (
            <>
              {open && (
                <button type="button" role="menuitem" onClick={pick(close, () => open(turn))} className={MENU_ITEM}>
                  {t.openDocument}
                  <span className="mt-0.5 block text-[0.8rem] leading-snug text-muted">{t.openDocumentHint}</span>
                </button>
              )}
              {onBranch && (
                <button type="button" role="menuitem" onClick={pick(close, () => onBranch(turn.messageId!))} className={MENU_ITEM}>
                  {t.branch}
                  <span className="mt-0.5 block text-[0.8rem] leading-snug text-muted">{t.branchHint}</span>
                </button>
              )}
              {keep && (
                <button type="button" role="menuitem" disabled={kept.state !== "idle"} onClick={pick(close, () => void kept.save())} className={MENU_ITEM}>
                  {kept.state === "saved" ? t.savedToProject : t.saveToProject}
                </button>
              )}
              {cost && <p className="label mt-1 border-t border-line px-2.5 pt-2 pb-1 text-faint">{cost}</p>}
            </>
          )}
        </Menu>
      ) : (
        cost && <span className="label text-faint">{cost}</span>
      )}
      {kept.state === "saved" && <span role="status" className="label text-faint">{t.savedToProject}</span>}
      {kept.failed && (
        <span role="alert" className="label text-rust">
          {kept.failed}
        </span>
      )}
      {pdf.failed && <span role="status" className="text-sm text-rust">{t.pdfFailed}</span>}
    </div>
  );
}
