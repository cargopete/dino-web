"use client";

import { useCallback, useEffect, useState } from "react";
import { unlockAudio } from "@/lib/call";
import { useCallOffered } from "@/lib/speech";
import { useI18n } from "@/lib/i18n";
import { useModels } from "@/lib/models";
import { useProjects } from "@/lib/projects";
import { useAgents } from "@/lib/agents";
import { type DocumentWritten, useChats } from "@/lib/useChats";
import { api } from "@/lib/api";
import { dropped, picked } from "@/lib/dropped";
import { notifyWhenDone } from "@/lib/push";
import { openingTurn, type Turn } from "@/lib/thread";
import type { Agent, ChatDocument, FileRef, ImageRef, Me } from "@/lib/types";
import type { HelpProgress } from "@/lib/help";
import { AgentEditor } from "./AgentEditor";
import { ChatDocuments } from "./ChatDocuments";
import { DocumentPanel } from "./DocumentPanel";
import { CallView } from "./CallView";
import { Composer } from "./Composer";
import { EmptyState } from "./EmptyState";
import { IconGhost, IconLock, IconMenu, IconPlus } from "./Icons";
import { LangToggle } from "./LangToggle";
import { MemoryPanel } from "./MemoryPanel";
import { HelpDancho } from "./HelpDancho";
import { MENU_ITEM, Menu } from "./Menu";
import { WhatsNew } from "./WhatsNew";
import { type DropOffer, offerFor, ProjectDrop } from "./ProjectDrop";
import { ProjectView } from "./ProjectView";
import { markdownOf } from "./SaveAsWord";
import { Sidebar } from "./Sidebar";
import { SourceViewer, SourceViewerContext, type Viewed, viewed } from "./SourceViewer";
import { Thread } from "./Thread";

type Props = { me: Me; onUsage: () => void; onSignOut: () => void; onDeleteAccount: () => void };

export function ChatApp({ me, onUsage, onSignOut, onDeleteAccount }: Props) {
  // Unknown until the panel first loads it; kept fresh by the stream's memory events.
  const [memory, setMemory] = useState<string | null>(null);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [help, setHelp] = useState<HelpProgress | null>(null);
  useEffect(() => {
    api.help.progress().then(setHelp, () => {});
  }, []);
  const helpProgress = useCallback((p: HelpProgress) => setHelp(p), []);
  // Shown only beside the chat it was opened from.
  const [doc, setDoc] = useState<{ chat: string; doc: ChatDocument } | null>(null);
  const [docRevision, setDocRevision] = useState(0);
  // Kept with the project it was made for, so it does not follow the person to another.
  const [dropOffer, setDropOffer] = useState<DropOffer | null>(null);
  // An upload still running reports here even after a newer offer replaced it, so it is ignored.
  const updateOffer = (next: DropOffer) => {
    setDropOffer((now) => (now?.items === next.items ? next : now));
    if (next.result?.added) setProjectRevision((r) => r + 1);
  };
  // Counts files added to the project page from outside it, so it reads the project again.
  const [projectRevision, setProjectRevision] = useState(0);
  // dancho wrote into a document: it opens beside the chat, or the open one shows the change.
  const written = async (chat: string, w: DocumentWritten) => {
    if (doc?.chat === chat && doc.doc.id === w.id) return setDocRevision((r) => r + 1);
    if (c.activeId !== chat) return;
    try {
      setDoc({ chat, doc: await api.documents.get(w.id) });
    } catch {}
  };
  const c = useChats(onUsage, me.usage.limit, setMemory, (chat, w) => void written(chat, w));
  const allModels = useModels();
  const { fresh } = allModels;
  useEffect(() => {
    if (!c.activeId) fresh();
  }, [c.activeId, fresh]);
  const names = Object.fromEntries(allModels.list.flatMap((m) => [[m.key, m.name], ...(m.backup ? [[m.backup.key, m.backup.name]] : [])]));
  const [socraticNext, setSocraticNext] = useState(false);
  const send = (text: string, images: ImageRef[] = [], files: FileRef[] = [], local: File[] = [], research = false, bgmamma = false) => {
    // A new chat has no row to keep the switch on until its first message makes one.
    const fresh = !c.activeId && socraticNext;
    if (fresh) setSocraticNext(false);
    void c.send(text, { model: models.current?.key, images, files, local, research, bgmamma, socratic: fresh || undefined, document: openDoc?.id });
  };
  const { t, chatTitle } = useI18n();
  // The plan as the person left it; the notice question must come from this tap.
  const startResearch = (plan: string[]) => {
    void notifyWhenDone();
    void c.send(t.researchStartAsk(plan), { model: models.current?.key, research: true, plan, document: openDoc?.id });
  };
  const [drawer, setDrawer] = useState(false);
  const projects = useProjects();
  // A project just made, whose page opens with its name ready to type.
  const [problem, setProblem] = useState<string | null>(null);
  // Set while a call is open; made in the tap that opened it.
  const [call, setCall] = useState<AudioContext | null>(null);
  // A sensitive chat masks what is typed before it leaves the tab; a spoken message could not be.
  const callOffered = useCallOffered(c.mode !== "sensitive");
  const openDoc = doc && doc.chat === c.activeId ? doc.doc : null;
  const [source, setSource] = useState<{ chat: string | null; source: Viewed } | null>(null);
  const openSource = source && source.chat === c.activeId ? source.source : null;
  const chat = c.activeId;
  // A citation of a project file opens beside the chat; any other link opens as a link.
  const viewSource = (s: Parameters<typeof viewed>[0]) => {
    const found = viewed(s);
    if (!found) return false;
    setDoc(null);
    setSource({ chat, source: found });
    return true;
  };
  const openReply = async (turn: Turn) => {
    const chat = c.activeId;
    if (!chat) return;
    try {
      setDoc({ chat, doc: await api.documents.open(chat, markdownOf(turn, t), turn.messageId) });
    } catch (e) {
      setProblem((e as Error).message);
    }
  };
  const found = c.chats.find((x) => x.id === c.activeId);
  const activeProject = c.projectNext ?? found?.project_id ?? null;
  // The project page takes its own drops; a chat in a project offers them to it.
  const dropTarget = c.activeId && c.mode === "kept" ? (found?.project_id ?? null) : null;
  // A project's own model is shown in its chats until the person picks another there.
  const [pickedIn, setPickedIn] = useState<string | null>(null);
  // An agent's model likewise, in its chats.
  const agents = useAgents();
  const [editing, setEditing] = useState<Agent | null | undefined>(undefined);
  const activeAgent = c.activeId ? (found?.agent_id ?? null) : (c.agentNext?.id ?? null);
  const agentName = found?.agent_name ?? c.agentNext?.name;
  const agentAvatar = found ? found.agent_avatar : c.agentNext?.avatar;
  const agentOf = agents.agents.find((a) => a.id === activeAgent);
  const ownModel = activeAgent ? agentOf?.default_model : projects.projects.find((p) => p.id === activeProject)?.default_model;
  const pickedKey = activeAgent ?? activeProject;
  const projectModel = allModels.list.find((m) => m.key === ownModel);
  const models = {
    ...allModels,
    current: projectModel && pickedIn !== pickedKey ? projectModel : allModels.current,
    choose: (key: string) => {
      setPickedIn(pickedKey);
      allModels.choose(key);
    },
  };
  const socratic = activeProject && c.mode === "kept" ? (c.activeId ? !!c.thread?.socratic : socraticNext) : null;
  const toggleSocratic = () => (c.activeId ? c.setSocratic(c.activeId, !socratic) : setSocraticNext(!socratic));
  const projectName = projects.projects.find((p) => p.id === activeProject)?.name ?? t.project;
  const inProject = c.mode === "kept" && activeProject !== null;
  const offerTo = dropTarget ?? (inProject ? c.projectNext : null);
  const title =
    c.mode === "sensitive"
      ? t.sensitiveChat
      : c.mode === "ghost"
        ? t.ghostChat
        : found
          ? chatTitle(found.title)
          : c.projectNext
            ? projectName
            : t.newChat;
  const openProject = (id: string) => c.openProject(id);
  const newProject = async (name: string) => {
    setDrawer(false);
    try {
      const project = await projects.create(name);
      c.openProject(project.id);
    } catch (e) {
      setProblem((e as Error).message);
    }
  };
  const ModeIcon = c.mode === "sensitive" ? IconLock : IconGhost;
  const modeButton = (mode: "ghost" | "sensitive", Icon: typeof IconGhost, start: string, leave: string) => (
    <button
      type="button"
      onClick={close(() => c.switchMode(mode))}
      aria-pressed={c.mode === mode}
      aria-label={c.mode === mode ? leave : start}
      title={c.mode === mode ? leave : start}
      className={`grid size-9 place-items-center rounded-[6px] transition hover:text-ink ${c.mode === mode ? "text-accent" : "text-muted"}`}
    >
      <Icon />
    </button>
  );
  const opening = c.agentNext?.opening.trim();
  const turns = c.thread?.turns ?? (opening ? [openingTurn(opening)] : []);
  const close = <T extends unknown[]>(fn: (...a: T) => void) => (...a: T) => {
    setDrawer(false);
    fn(...a);
  };

  return (
    <SourceViewerContext value={viewSource}>
    <div className="flex h-dvh overflow-hidden">
      <Sidebar
        chats={c.chats}
        activeId={c.activeId}
        open={drawer}
        onClose={() => setDrawer(false)}
        onNew={close(() => c.select(null))}
        onSelect={close((id: string) => c.select(id))}
        onRename={c.rename}
        onDelete={c.remove}
        me={me}
        onSignOut={onSignOut}
        onDeleteAccount={onDeleteAccount}
        onMemory={close(() => setMemoryOpen(true))}
        onHelp={close(() => setHelpOpen(true))}
        help={help}
        projects={projects.projects}
        projectsFailed={projects.failed}
        activeProject={activeProject}
        onNewProject={(name) => void newProject(name)}
        onOpenProject={close(openProject)}
        onMove={(id, project) => void c.move(id, project)}
        onPin={(id, pinned) => void c.pin(id, pinned)}
        agents={agents.agents}
        activeAgent={activeAgent}
        onStartAgent={close((a: Agent) => c.startWithAgent(a))}
        onEditAgent={close((a: Agent | null) => setEditing(a))}
      />
      {editing !== undefined && (
        <AgentEditor
          agent={editing}
          models={allModels.list}
          onSaved={(a) => {
            agents.saved(a);
            void c.refreshChats().catch(() => {});
          }}
          onDeleted={(id) => {
            agents.removed(id);
            void c.refreshChats().catch(() => {});
          }}
          onStart={(a) => c.startWithAgent(a)}
          onClose={() => setEditing(undefined)}
        />
      )}
      <WhatsNew />
      {helpOpen && <HelpDancho onProgress={helpProgress} onClose={() => setHelpOpen(false)} />}
      {memoryOpen && <MemoryPanel memory={memory} onChange={setMemory} onClose={() => setMemoryOpen(false)} />}
      <main
        className="flex min-w-0 flex-1 flex-col"
        onDragOver={(e) => {
          if (dropTarget && e.dataTransfer.types.includes("Files")) e.preventDefault();
        }}
        onDrop={(e) => {
          if (!dropTarget || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          void dropped(e.dataTransfer).then((items) => items.length && setDropOffer(offerFor(dropTarget, items)));
        }}
      >
        <header className="flex h-14 shrink-0 items-center gap-2 border-b border-line px-3 sm:px-5">
          <button
            type="button"
            onClick={() => setDrawer(true)}
            aria-label={t.openList}
            className="grid size-9 place-items-center rounded-[6px] text-muted hover:text-ink md:hidden"
          >
            <IconMenu />
          </button>
          <p className="flex min-w-0 flex-1 items-center gap-2 text-[0.95rem] font-medium">
            {c.mode !== "kept" && <ModeIcon width={16} height={16} className="shrink-0 text-accent" />}
            {found?.project_id && (
              <>
                <button
                  type="button"
                  onClick={() => openProject(found.project_id!)}
                  title={t.openProject}
                  className="max-w-[40%] shrink-0 truncate text-muted hover:text-accent"
                >
                  {projectName}
                </button>
                <span className="text-faint" aria-hidden="true">
                  /
                </span>
              </>
            )}
            {agentName && (
              <>
                <button
                  type="button"
                  onClick={() => agentOf && setEditing(agentOf)}
                  title={t.agentEdit}
                  className="max-w-[40%] shrink-0 truncate text-muted hover:text-accent"
                >
                  {agentAvatar && <span className="mr-1">{agentAvatar}</span>}
                  {agentName}
                </button>
                <span className="text-faint" aria-hidden="true">
                  /
                </span>
              </>
            )}
            <span className="truncate">{title}</span>
          </p>
          <div className="hidden sm:contents">
            {modeButton("ghost", IconGhost, t.ghostStart, t.ghostLeave)}
            {modeButton("sensitive", IconLock, t.sensitiveStart, t.sensitiveLeave)}
          </div>
          {/* A phone's header has room for the title only if the two modes share a button. */}
          <div className="sm:hidden">
            <Menu
              label={t.chatModes}
              place="down"
              className={`grid size-9 place-items-center rounded-[6px] transition hover:text-ink ${c.mode === "kept" ? "text-muted" : "text-accent"}`}
              trigger={<ModeIcon />}
            >
              {(shut) => (
                <>
                  <button type="button" role="menuitem" onClick={() => {
                      shut();
                      c.switchMode("ghost");
                    }} className={`${MENU_ITEM} flex items-center gap-2.5`}>
                    <IconGhost width={16} height={16} className="shrink-0 text-muted" />
                    {c.mode === "ghost" ? t.ghostLeave : t.ghostStart}
                  </button>
                  <button type="button" role="menuitem" onClick={() => {
                      shut();
                      c.switchMode("sensitive");
                    }} className={`${MENU_ITEM} flex items-center gap-2.5`}>
                    <IconLock width={16} height={16} className="shrink-0 text-muted" />
                    {c.mode === "sensitive" ? t.sensitiveLeave : t.sensitiveStart}
                  </button>
                </>
              )}
            </Menu>
          </div>
          <button
            type="button"
            onClick={() => c.select(null)}
            aria-label={t.newChat}
            className="grid size-9 place-items-center rounded-[6px] text-muted hover:text-ink md:hidden"
          >
            <IconPlus />
          </button>
          {c.mode === "kept" && c.activeId && <ChatDocuments chat={c.activeId} open={openDoc?.id ?? null} onOpen={(d) => setDoc({ chat: c.activeId!, doc: d })} />}
          <div className="hidden sm:block">
            <LangToggle />
          </div>
        </header>
        {problem && (
          <div role="alert" className="flex items-center gap-3 border-b border-line bg-wash-rust px-5 py-2 text-sm">
            <span className="label text-rust">{t.error}</span>
            <span className="min-w-0 flex-1 truncate">{problem}</span>
            <button type="button" onClick={() => setProblem(null)} className="label text-muted hover:text-ink">
              {t.dismiss}
            </button>
          </div>
        )}
        {c.listError && (
          <div role="alert" className="flex items-center gap-3 border-b border-line bg-wash-rust px-5 py-2 text-sm">
            <span className="label text-rust">{t.error}</span>
            <span className="min-w-0 flex-1 truncate">{t[`${c.listError.kind}Failed`]}: {c.listError.detail}</span>
            <button type="button" onClick={c.dismissError} className="label text-muted hover:text-ink">
              {t.dismiss}
            </button>
          </div>
        )}
        {c.thread?.error ? (
          <div className="mx-auto w-full max-w-3xl flex-1 px-6 py-10">
            <p className="kicker mb-2">{t.chatUnavailable}</p>
            <p className="text-muted">{c.thread.error}</p>
          </div>
        ) : turns.length ? (
          <Thread turns={turns} names={names} busy={c.busy} ghost={c.mode !== "kept"} project={activeProject} restore={c.restore} onSend={(text) => void send(text)} onContinue={() => void c.carryOn()} onRetry={() => void c.retry(models.current?.key)} onSplit={(reply) => c.activeId && void c.split(c.activeId, reply)} onBranch={(reply) => c.activeId && void c.branch(c.activeId, reply)} onOpenDocument={(turn) => void openReply(turn)} onResearch={startResearch} onResearchAgain={(question) => send(question, [], [], [], true)} />
        ) : c.activeId && !c.thread ? (
          <div className="flex-1" aria-busy="true" />
        ) : c.projectNext ? (
          <ProjectView
            key={c.projectNext}
            id={c.projectNext}
            chats={c.chats.filter((x) => x.project_id === c.projectNext)}
            onOpenChat={(id) => c.select(id)}
            onRenameChat={c.rename}
            onDeleteChat={c.remove}
            projects={projects.projects}
            onMoveChat={(id, project) => void c.move(id, project)}
            onPinChat={(id, pinned) => void c.pin(id, pinned)}
            onChanged={projects.changed}
            models={allModels.list}
            onStart={(prompt) => void send(prompt)}
            revision={projectRevision}
            onDeleted={(kept) => {
              projects.removed(c.projectNext!);
              c.dropProject(c.projectNext!, kept);
            }}
          />
        ) : c.agentNext ? (
          <div className="mx-auto w-full max-w-3xl flex-1 px-6 py-10">
            <p className="kicker mb-2">
              {c.agentNext.avatar && <span className="mr-1">{c.agentNext.avatar}</span>}
              {c.agentNext.name}
            </p>
            {c.agentNext.description && <p className="text-muted">{c.agentNext.description}</p>}
          </div>
        ) : (
          <EmptyState
            mode={c.mode}
            onPick={(prompt) => void send(prompt)}
            resume={c.leftIdle && { title: c.leftIdle.title, onResume: () => c.select(c.leftIdle!.id) }}
          />
        )}
        {offerTo && dropOffer?.project === offerTo && (
          <ProjectDrop key={`drop-${offerTo}`} offer={dropOffer} onUpdate={updateOffer} onClose={() => setDropOffer(null)} />
        )}
        <Composer
          key={c.mode}
          busy={c.busy}
          onSend={send}
          onStop={c.stop}
          autoFocusKey={c.activeId ?? "new"}
          models={models}
          mode={c.mode}
          socratic={socratic === null ? undefined : { on: socratic, toggle: toggleSocratic }}
          onProjectFiles={offerTo ? (files) => setDropOffer(offerFor(offerTo, picked(files))) : undefined}
          placeholder={inProject ? t.projectPlaceholder(projectName) : agentName ? t.agentPlaceholder(agentName) : undefined}
          onCall={callOffered ? () => setCall(unlockAudio()) : undefined}
        />
      </main>
      {openDoc && <DocumentPanel key={openDoc.id} doc={openDoc} project={found?.project_id ?? null} revision={docRevision} onClose={() => setDoc(null)} />}
      {openSource && !openDoc && <SourceViewer key={openSource.url} source={openSource} onClose={() => setSource(null)} />}
      {call && (
        <CallView
          ctx={call}
          send={(text, listen) => c.send(text, { call: true, listen })}
          stop={c.stop}
          onClose={() => setCall(null)}
        />
      )}
    </div>
    </SourceViewerContext>
  );
}
