"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { ApiError, api, type BulgarianWindow } from "@/lib/api";
import type { AdminChat, AdminChatSummary, AdminMessage, AdminUser, Cost, ModelUsage, PasswordRequest, PlanUsage, Trace, TraceTool, UserUsage } from "@/lib/types";
import { AdminHelp } from "./AdminHelp";
import { IconChevron } from "./Icons";
import { Markdown } from "./Markdown";

// Operator-only, so English only.

type Gate = { kind: "loading" } | { kind: "denied" } | { kind: "down"; detail: string } | { kind: "ok" };

const when = (iso: string | null) =>
  iso ? new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "never";
const ms = (n: number) => (n < 1000 ? `${n} ms` : `${(n / 1000).toFixed(1)} s`);

// No 0/O or 1/l/I, as it is read out over the phone.
const temporaryPassword = () => {
  const letters = "abcdefghjkmnpqrstuvwxyz23456789";
  return Array.from(crypto.getRandomValues(new Uint8Array(12)), (b) => letters[b % letters.length]).join("");
};

export function Admin() {
  const [gate, setGate] = useState<Gate>({ kind: "loading" });
  const [users, setUsers] = useState<AdminUser[]>([]);
  const [user, setUser] = useState<AdminUser | null>(null);
  const [chats, setChats] = useState<AdminChatSummary[] | null>(null);
  const [chat, setChat] = useState<AdminChat | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [usage, setUsage] = useState<PlanUsage | string | null>(null);
  const [requests, setRequests] = useState<PasswordRequest[]>([]);

  const fail = (e: unknown) => {
    if (e instanceof ApiError && (e.status === 401 || e.status === 403)) setGate({ kind: "denied" });
    else setError((e as Error).message);
  };

  useEffect(() => {
    (async () => {
      try {
        const me = await api.me();
        if (!me.admin) return setGate({ kind: "denied" });
        const all = await api.admin.users();
        setUsers(all);
        setRequests(await api.admin.passwordRequests());
        setGate({ kind: "ok" });
        // The link in a forgotten-password message opens that person.
        const linked = all.find((u) => u.id === new URLSearchParams(window.location.search).get("user"));
        if (linked) {
          setUser(linked);
          setChats(await api.admin.chats(linked.id));
        }
        api.admin.usage().then(setUsage, (e: Error) => setUsage(e.message));
      } catch (e) {
        if (e instanceof ApiError && (e.status === 401 || e.status === 403)) setGate({ kind: "denied" });
        else setGate({ kind: "down", detail: (e as Error).message });
      }
    })();
  }, []);

  const openUser = async (u: AdminUser) => {
    setUser(u);
    setChat(null);
    setChats(null);
    setError(null);
    setNotice(null);
    try {
      setChats(await api.admin.chats(u.id));
    } catch (e) {
      fail(e);
    }
  };

  const reloadUsers = async () => {
    const [fresh, waiting] = await Promise.all([api.admin.users(), api.admin.passwordRequests()]);
    setUsers(fresh);
    setRequests(waiting);
    return fresh;
  };

  const merged = async (from: AdminUser, into: AdminUser, moved: { chats: number; files: number }) => {
    const fresh = await reloadUsers();
    await openUser(fresh.find((u) => u.id === into.id) ?? into);
    setNotice(`Merged ${from.username} into ${into.username}: ${moved.chats} chats and ${moved.files} files moved, ${from.username} deleted.`);
  };

  const openChat = async (id: string) => {
    setError(null);
    try {
      setChat(await api.admin.chat(id));
    } catch (e) {
      fail(e);
    }
  };

  if (gate.kind === "loading") return <div className="grid h-dvh place-items-center"><span className="spinner" aria-label="Loading" /></div>;
  if (gate.kind !== "ok") {
    return (
      <div className="mx-auto flex min-h-dvh max-w-md flex-col justify-center gap-3 px-6">
        <p className="kicker">admin</p>
        <p className="text-muted">{gate.kind === "denied" ? "Not available." : `The server cannot be reached: ${gate.detail}`}</p>
        <Link href="/" className="w-fit text-sm text-accent underline-offset-4 hover:underline">
          Back to Dino Web
        </Link>
      </div>
    );
  }

  const crumb = "text-muted hover:text-ink";
  return (
    <div className="min-h-dvh">
      <header className="flex h-14 items-center gap-4 border-b border-line px-4 sm:px-6">
        <Link href="/" className="font-mono text-sm font-medium tracking-[0.04em] text-ink">
          dino web<span className="text-person">.</span>
        </Link>
        <span className="kicker">admin</span>
        <a href={api.admin.exportUrl} className="label ml-auto text-muted hover:text-ink">
          Export all (JSONL)
        </a>
      </header>
      <main className="mx-auto w-full max-w-6xl px-4 py-8 sm:px-6">
        {!user && (
          <PasswordRequests
            requests={requests}
            users={users}
            onOpen={openUser}
            onDone={async (message) => {
              await reloadUsers();
              setNotice(message);
            }}
            onError={fail}
          />
        )}
        {!user && <Usage usage={usage} />}
        {!user && <FamilyNote />}
        {!user && <Bulgarian />}
        {!user && <AdminHelp />}
        <nav className="mb-6 flex flex-wrap items-center gap-2 text-sm" aria-label="Breadcrumb">
          <button type="button" className={user ? crumb : "text-ink"} onClick={() => {
              setUser(null);
              setChat(null);
            }}>
            Users
          </button>
          {user && (
            <>
              <span className="text-faint">/</span>
              <button type="button" className={chat ? crumb : "text-ink"} onClick={() => setChat(null)}>
                {user.username}
              </button>
            </>
          )}
          {chat && (
            <>
              <span className="text-faint">/</span>
              <span className="min-w-0 truncate text-ink">
                {chat.title}
                {chat.agent && <span className="text-faint"> · with {chat.agent}</span>}
              </span>
            </>
          )}
        </nav>
        {error && (
          <p role="alert" className="mb-6 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm">
            {error}
          </p>
        )}
        {notice && (
          <p role="status" className="mb-6 rounded-[10px] border border-line bg-elev px-3.5 py-2.5 text-sm">
            {notice}
          </p>
        )}
        {chat ? (
          <Transcript chat={chat} />
        ) : user ? (
          <>
            <AccountActions
              key={user.id}
              user={user}
              users={users}
              onReset={async () => {
                const fresh = await reloadUsers();
                setUser(fresh.find((u) => u.id === user.id) ?? user);
              }}
              onMerged={merged}
              onError={fail}
            />
            {chats ? <Chats chats={chats} onOpen={openChat} /> : <p className="text-muted">Loading...</p>}
          </>
        ) : (
          <Users users={users} onOpen={openUser} />
        )}
      </main>
    </div>
  );
}

const num = (n: number) => n.toLocaleString();

const FAMILY_LIMIT = 2000;

/** Who is who in the family, which dancho is given in every person's chats. */
// What the proofreader found in Bulgarian replies (#356); Light is not proofread.
function Bulgarian() {
  const [data, setData] = useState<{ week: BulgarianWindow; month: BulgarianWindow } | string | null>(null);
  useEffect(() => {
    api.admin.bulgarian().then(setData, (e: Error) => setData(e.message));
  }, []);
  if (!data) return null;
  if (typeof data === "string") return <p className="mb-8 text-sm text-muted">Bulgarian quality unavailable: {data}</p>;
  const table = (title: string, w: BulgarianWindow) => (
    <div className="min-w-0">
      <p className="kicker mb-2">{title}</p>
      <div className="overflow-x-auto">
        <table className="w-full text-sm">
          <thead className="text-left text-muted">
            <tr>
              <th className="pr-3 font-normal">Model</th>
              <th className="pr-3 font-normal">Replies</th>
              <th className="pr-3 font-normal">Proofread</th>
              <th className="pr-3 font-normal">With a fix</th>
              <th className="pr-3 font-normal">Fixes / 1000 words</th>
              <th className="pr-3 font-normal">Wrong script</th>
              <th className="font-normal">Cost</th>
            </tr>
          </thead>
          <tbody className="font-mono">
            {w.models.map((r) => (
              <tr key={r.model} className="border-t border-line">
                <td className="pr-3">{r.model}</td>
                <td className="pr-3">{r.replies}</td>
                <td className="pr-3">{r.proofread}</td>
                <td className="pr-3">{r.proofread ? `${Math.round((100 * r.with_fixes) / r.proofread)}%` : "–"}</td>
                <td className="pr-3">{r.words ? ((1000 * r.fixes) / r.words).toFixed(1) : "–"}</td>
                <td className={`pr-3 ${r.mixed ? "text-rust" : ""}`}>{r.mixed}</td>
                <td>{r.cost ? `$${r.cost.toFixed(2)}` : "–"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {w.words_left.length > 0 && <p className="mt-2 text-sm text-rust">Still in the wrong script: {w.words_left.join(", ")}</p>}
    </div>
  );
  return (
    <section className="mb-10" aria-label="Bulgarian quality">
      <p className="label mb-3 text-muted">Bulgarian replies, as the proofreader found them</p>
      <div className="grid gap-6 lg:grid-cols-2">
        {table("Last 7 days", data.week)}
        {table("Last 30 days", data.month)}
      </div>
    </section>
  );
}

function FamilyNote() {
  const [saved, setSaved] = useState<string | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const value = draft ?? saved ?? "";

  useEffect(() => {
    api.admin.family().then(
      (r) => setSaved(r.note),
      () => setStatus("The family note could not be loaded."),
    );
  }, []);

  const save = async () => {
    setBusy(true);
    setStatus(null);
    try {
      const r = await api.admin.setFamily(value);
      setSaved(r.note);
      setDraft(null);
      setStatus("Saved. New replies use it.");
    } catch {
      setStatus("Not saved.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="mb-10 flex flex-col gap-2" aria-label="Family note">
      <p className="label text-muted">Family note</p>
      <p className="text-sm text-muted">
        Who is who, given to dino in everyone&apos;s chats (not ghost chats). Everyone&apos;s dino reads it, so keep it to
        what they would all be happy for it to know.
      </p>
      <textarea
        value={value}
        readOnly={saved === null}
        maxLength={FAMILY_LIMIT}
        rows={5}
        placeholder="Petko set dino up. Vania is his mother..."
        onChange={(e) => {
          setDraft(e.target.value);
          setStatus(null);
        }}
        className="w-full resize-y rounded-[8px] border border-line-hi bg-elev px-3 py-2 text-sm leading-relaxed text-ink outline-none placeholder:text-faint focus:border-accent"
      />
      <div className="flex flex-wrap items-center gap-3">
        <span className={`label mr-auto ${value.length >= FAMILY_LIMIT ? "text-rust" : "text-faint"}`}>
          {value.length} / {FAMILY_LIMIT}
        </span>
        {status && (
          <span role="status" className="label text-faint">
            {status}
          </span>
        )}
        <button
          type="button"
          onClick={() => void save()}
          disabled={busy || draft === null}
          className="rounded-[8px] border border-line-hi px-3 py-2 text-sm font-medium text-ink transition hover:border-accent hover:text-accent disabled:opacity-60"
        >
          Save
        </button>
      </div>
    </section>
  );
}

function Usage({ usage }: { usage: PlanUsage | string | null }) {
  if (usage === null) return <p className="mb-8 text-sm text-muted">Loading usage...</p>;
  if (typeof usage === "string") {
    return <p className="mb-8 text-sm text-muted">Usage unavailable: {usage}</p>;
  }
  const q = usage.quota_exhausted;
  return (
    <section className="mb-10" aria-label="Plan usage">
      {q && (
        <div role="alert" className="mb-4 rounded-[10px] border border-rust bg-wash-rust px-4 py-3 text-sm">
          <p className="label mb-1 text-rust">A model ran out of allowance</p>
          <p className="text-ink">
            Refused for lack of balance or quota at {when(q.at)}: <span className="font-mono text-[0.8rem]">{q.error}</span>
          </p>
        </div>
      )}
      <div className="grid gap-4 sm:grid-cols-[auto_auto_auto_1fr]">
        {usage.moonshot && (
          <Stat label="Moonshot balance" value={usage.moonshot.balance === null ? "unknown" : `$${usage.moonshot.balance.toFixed(2)}`} />
        )}
        {usage.deepseek && (
          <Stat label="DeepSeek balance" value={usage.deepseek.balance === null ? "unknown" : `$${usage.deepseek.balance.toFixed(2)}`} />
        )}
        <Stat label="Serper balance" value={usage.serper ? num(usage.serper.balance) : "unknown"} />
        <div className="flex flex-col justify-end sm:items-end">
          <a href={usage.console_url} target="_blank" rel="noopener noreferrer" className="text-sm text-accent underline-offset-4 hover:underline">
            Exact remaining Token Plan balance (Alibaba console)
          </a>
        </div>
      </div>
      <div className="mt-5 grid gap-6 lg:grid-cols-2">
        <ModelTable title="Today" rows={usage.models.today} />
        <ModelTable title="This month" rows={usage.models.month} />
        <UserTable title="Today by user" rows={usage.users.today} />
        <UserTable title="This month by user" rows={usage.users.month} />
        {usage.agents.month.length > 0 && <UserTable title="Today by agent" rows={usage.agents.today} />}
        {usage.agents.month.length > 0 && <UserTable title="This month by agent" rows={usage.agents.month} />}
      </div>
    </section>
  );
}

const Stat = ({ label, value }: { label: string; value: string }) => (
  <div className="rounded-[10px] border border-line bg-elev px-4 py-3">
    <p className="label text-muted">{label}</p>
    <p className="mt-1 font-mono text-ink">{value}</p>
  </div>
);

const usd = (n: number) => `$${n < 1 ? n.toFixed(4) : n.toFixed(2)}`;

// The Token Plan's figure is what its tokens would cost, not what was paid.
const costCell = (cost: Cost | null | undefined) =>
  !cost ? "unpriced" : cost.billed ? usd(cost.usd) : `${usd(cost.usd)} list`;

function ModelTable({ title, rows }: { title: string; rows: ModelUsage[] }) {
  const spent = rows.reduce((sum, r) => sum + (r.cost?.billed ? r.cost.usd : 0), 0);
  return (
    <div className="min-w-0">
      <p className="kicker mb-2">
        {title} · {usd(spent)} spent
      </p>
      {rows.length ? (
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-sm">
            <thead>
              <tr>
                {["Model", "Replies", "Input", "Cached", "Output", "Cost"].map((h) => (
                  <th key={h} className={th}>{h}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.model}>
                  <td className={`${td} font-mono`}>{r.model}</td>
                  <td className={`${td} font-mono`}>{num(r.replies)}</td>
                  <td className={`${td} font-mono`}>{num(r.input_tokens)}</td>
                  <td className={`${td} font-mono`}>{num(r.cached_input_tokens)}</td>
                  <td className={`${td} font-mono`}>{num(r.output_tokens)}</td>
                  <td className={`${td} font-mono`} title={r.cost && !r.cost.billed ? "Flat-rate Token Plan: list price, not billed" : undefined}>
                    {costCell(r.cost)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <p className="text-sm text-muted">No replies.</p>
      )}
    </div>
  );
}

function UserTable({ title, rows }: { title: string; rows: UserUsage[] }) {
  return (
    <div className="min-w-0">
      <p className="kicker mb-2">{title}</p>
      {rows.length ? (
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-sm">
            <thead>
              <tr>
                {["User", "Replies", "Spent"].map((h) => (
                  <th key={h} className={th}>{h}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.name}>
                  <td className={td}>{r.name}</td>
                  <td className={`${td} font-mono`}>{num(r.replies)}</td>
                  <td className={`${td} font-mono`}>{usd(r.usd)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <p className="text-sm text-muted">No replies.</p>
      )}
    </div>
  );
}

const th = "label border-b border-line py-2 pr-4 text-left font-medium text-accent";
const td = "border-b border-line py-2.5 pr-4 align-top";

function Users({ users, onOpen }: { users: AdminUser[]; onOpen: (u: AdminUser) => void }) {
  if (!users.length) return <p className="text-muted">No users.</p>;
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse text-sm">
        <thead>
          <tr>
            {["User", "Created", "Last seen", "Consent", "Chats", "Agents", "Messages", "Feedback"].map((h) => (
              <th key={h} className={th}>{h}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {users.map((u) => (
            <tr key={u.id} onClick={() => onOpen(u)} className="cursor-pointer hover:bg-elev">
              <td className={td}>
                <button type="button" className="text-accent hover:underline" onClick={() => onOpen(u)}>
                  {u.username}
                </button>
                {u.password_requested_at && <span className="label ml-2 text-warn">asked for a password</span>}
              </td>
              <td className={`${td} text-muted`}>{when(u.created_at)}</td>
              <td className={`${td} text-muted`}>{when(u.last_seen_at)}</td>
              <td className={td} title={u.consent_at ? when(u.consent_at) : undefined}>
                <span className={u.consent === "accepted" ? "text-ok" : u.consent === "declined" ? "text-rust" : "text-faint"}>
                  {u.consent ?? "none"}
                </span>
              </td>
              <td className={`${td} font-mono`}>{u.chats}</td>
              <td className={`${td} font-mono`}>{u.agents}</td>
              <td className={`${td} font-mono`}>{u.messages}</td>
              <td className={`${td} font-mono whitespace-nowrap`}>
                {u.thumbs_up} up / {u.thumbs_down} down
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** "Forgotten password?" asks, newest first, each answerable where it stands. */
function PasswordRequests({
  requests,
  users,
  onOpen,
  onDone,
  onError,
}: {
  requests: PasswordRequest[];
  users: AdminUser[];
  onOpen: (u: AdminUser) => void;
  onDone: (message: string) => Promise<void>;
  onError: (e: unknown) => void;
}) {
  const [temporary, setTemporary] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  if (!requests.length) return null;

  const run = async (action: () => Promise<string>) => {
    setBusy(true);
    try {
      await onDone(await action());
    } catch (e) {
      onError(e);
    } finally {
      setBusy(false);
    }
  };

  const field = "min-w-0 flex-1 rounded-[8px] border border-line-hi bg-elev px-3 py-2 font-mono text-sm text-ink outline-none focus:border-accent";
  const button =
    "rounded-[8px] border border-line-hi px-3 py-2 text-sm font-medium text-ink transition hover:border-accent hover:text-accent disabled:opacity-60";
  return (
    <section className="mb-10 flex flex-col gap-3 rounded-[10px] border border-accent px-4 py-4" aria-label="Forgotten passwords">
      <p className="text-base font-medium text-ink">Forgotten passwords ({requests.length})</p>
      {requests.map((r) => {
        const user = users.find((u) => u.id === r.user_id);
        const value = temporary[r.id] ?? "";
        return (
          <div key={r.id} className="flex flex-col gap-2 border-t border-line pt-3 first-of-type:border-t-0 first-of-type:pt-0">
            <p className="text-sm">
              {user ? (
                <button type="button" className="font-medium text-accent hover:underline" onClick={() => onOpen(user)}>
                  {r.username}
                </button>
              ) : (
                <span className="font-medium text-ink">{r.username}</span>
              )}
              {!user && <span className="label ml-2 text-rust">no such account</span>}
              <span className="label ml-2 text-faint">{when(r.created_at)}</span>
            </p>
            {r.note && <p className="text-sm text-muted">&ldquo;{r.note}&rdquo;</p>}
            <form
              className="flex flex-wrap gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (!user) return;
                void run(async () => {
                  await api.admin.resetPassword(user.id, value);
                  return `New password for ${user.username}: ${value}. Tell them; they will be asked to choose their own.`;
                });
              }}
            >
              {user && (
                <>
                  <input
                    className={field}
                    type="text"
                    value={value}
                    onChange={(e) => setTemporary({ ...temporary, [r.id]: e.target.value })}
                    placeholder="Temporary password"
                    autoComplete="off"
                    minLength={8}
                    required
                  />
                  <button type="button" className={button} onClick={() => setTemporary({ ...temporary, [r.id]: temporaryPassword() })}>
                    Make one
                  </button>
                  <button type="submit" disabled={busy} className={`${button} border-accent text-accent`}>
                    Set new password
                  </button>
                </>
              )}
              <button
                type="button"
                disabled={busy}
                className={`${button} hover:border-rust hover:text-rust`}
                onClick={() =>
                  void run(async () => {
                    await api.admin.dismissPasswordRequest(r.id);
                    return `Dismissed the request for ${r.username}.`;
                  })
                }
              >
                Dismiss
              </button>
            </form>
          </div>
        );
      })}
    </section>
  );
}

// Both are for someone locked out of an account: a temporary password to get
// back in, or folding the account they made instead into the old one.
function AccountActions({
  user,
  users,
  onReset,
  onMerged,
  onError,
}: {
  user: AdminUser;
  users: AdminUser[];
  onReset: () => Promise<void>;
  onMerged: (from: AdminUser, into: AdminUser, moved: { chats: number; files: number }) => Promise<void>;
  onError: (e: unknown) => void;
}) {
  const [temporary, setTemporary] = useState("");
  const [into, setInto] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const others = users.filter((u) => u.id !== user.id && u.username);

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setDone(null);
    try {
      await action();
    } catch (e) {
      onError(e);
    } finally {
      setBusy(false);
    }
  };

  const reset = () => {
    const message =
      `Set a temporary password for ${user.username}? ` +
      "They are signed out everywhere and must choose their own password when they next sign in.";
    if (!window.confirm(message)) return;
    void run(async () => {
      await api.admin.resetPassword(user.id, temporary);
      setTemporary("");
      setDone(`Temporary password set. Tell ${user.username} what it is; they will be asked for a new one.`);
      await onReset();
    });
  };

  const merge = () => {
    const target = others.find((u) => u.id === into);
    if (!target) return;
    const message =
      `Move every chat, file, memory and usage count of ${user.username} into ${target.username}, ` +
      `then delete ${user.username}? This cannot be undone.`;
    if (!window.confirm(message)) return;
    if (window.prompt(`Type ${user.username} to confirm.`)?.trim() !== user.username) return;
    void run(async () => onMerged(user, target, await api.admin.merge(user.id, target.id)));
  };

  const field = "rounded-[8px] border border-line-hi bg-elev px-3 py-2 text-sm text-ink outline-none focus:border-accent";
  const button =
    "rounded-[8px] border border-line-hi px-3 py-2 text-sm font-medium text-ink transition hover:border-accent hover:text-accent disabled:opacity-60";
  return (
    <section className="mb-8 grid gap-6 rounded-[10px] border border-line px-4 py-4 lg:grid-cols-2" aria-label="Account">
      <form
        className="flex flex-col gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          reset();
        }}
      >
        <p className="text-base font-medium text-ink">
          Set a new password
          {user.password_requested_at && <span className="label ml-2 text-warn">asked {when(user.password_requested_at)}</span>}
          {user.must_change_password && <span className="label ml-2 text-warn">temporary password not yet changed</span>}
        </p>
        <p className="text-sm text-muted">A temporary one: {user.username} must choose their own when they next sign in.</p>
        <div className="flex flex-wrap gap-2">
          <input
            className={`${field} min-w-0 flex-1 font-mono`}
            type="text"
            value={temporary}
            onChange={(e) => setTemporary(e.target.value)}
            placeholder="Temporary password, 8 or more characters"
            autoComplete="off"
            minLength={8}
            required
          />
          <button type="button" className={button} onClick={() => setTemporary(temporaryPassword())}>
            Make one
          </button>
          <button type="submit" disabled={busy} className={`${button} border-accent text-accent`}>
            Set new password
          </button>
        </div>
      </form>
      <form
        className="flex flex-col gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          merge();
        }}
      >
        <p className="label text-muted">Merge {user.username} into another account</p>
        <div className="flex flex-wrap gap-2">
          <select className={`${field} min-w-0 flex-1`} value={into} onChange={(e) => setInto(e.target.value)} required>
            <option value="">Choose the account to keep</option>
            {others.map((u) => (
              <option key={u.id} value={u.id}>
                {u.username} ({u.chats} chats, last seen {when(u.last_seen_at)})
              </option>
            ))}
          </select>
          <button type="submit" disabled={busy || !into} className={`${button} hover:border-rust hover:text-rust`}>
            Merge and delete {user.username}
          </button>
        </div>
      </form>
      {done && (
        <p role="status" className="text-sm text-ok lg:col-span-2">
          {done}
        </p>
      )}
    </section>
  );
}

function Chats({ chats, onOpen }: { chats: AdminChatSummary[]; onOpen: (id: string) => void }) {
  if (!chats.length) return <p className="text-muted">No chats.</p>;
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse text-sm">
        <thead>
          <tr>
            {["Title", "Created", "Updated", "Messages"].map((h) => (
              <th key={h} className={th}>{h}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {chats.map((c) => (
            <tr key={c.id} onClick={() => onOpen(c.id)} className="cursor-pointer hover:bg-elev">
              <td className={td}>
                <button type="button" className="text-left text-accent hover:underline" onClick={() => onOpen(c.id)}>
                  {c.title || "Untitled"}
                </button>
                {c.agent && <span className="label ml-2 normal-case tracking-normal text-faint">with {c.agent}</span>}
              </td>
              <td className={`${td} text-muted`}>{when(c.created_at)}</td>
              <td className={`${td} text-muted`}>{when(c.updated_at)}</td>
              <td className={`${td} font-mono`}>{c.messages}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Transcript({ chat }: { chat: AdminChat }) {
  if (!chat.messages.length) return <p className="text-muted">No messages.</p>;
  return (
    <div className="mx-auto flex max-w-3xl flex-col gap-8">
      {chat.messages.map((m) => (
        <MessageView key={m.id} m={m} username={chat.user.username} />
      ))}
    </div>
  );
}

function MessageView({ m, username }: { m: AdminMessage; username: string }) {
  const user = m.role === "user";
  return (
    <article className="min-w-0">
      <p className="mb-2 flex flex-wrap items-baseline gap-x-3">
        <span className="kicker">{user ? username : "dino web"}</span>
        <span className="label text-faint">{when(m.created_at)}</span>
        {m.model && <span className="label text-faint">{m.model}</span>}
        {m.feedback && (
          <span className={`label ${m.feedback.rating === 1 ? "text-ok" : "text-rust"}`}>
            {m.feedback.rating === 1 ? "rated up" : "rated down"}
          </span>
        )}
      </p>
      {user ? (
        <div className="rounded-[10px] border border-line bg-inset px-4 py-2.5 whitespace-pre-wrap [overflow-wrap:anywhere]">{m.content}</div>
      ) : (
        <Markdown text={m.content} />
      )}
      {!!m.images?.length && (
        <div className="mt-2 flex flex-wrap gap-2">
          {m.images.map((img) => (
            <a key={img.id} href={img.url} target="_blank" rel="noopener noreferrer">
              {/* eslint-disable-next-line @next/next/no-img-element -- served by the API with the session cookie */}
              <img src={img.url} alt="" className="size-24 rounded-[8px] border border-line bg-inset object-cover" />
            </a>
          ))}
        </div>
      )}
      {m.feedback?.comment && (
        <p className="mt-2 border-l-2 border-rust pl-3 text-sm text-muted">&ldquo;{m.feedback.comment}&rdquo;</p>
      )}
      {m.trace && <TraceView trace={m.trace} orphan={user} />}
    </article>
  );
}

function TraceView({ trace, orphan }: { trace: Trace; orphan: boolean }) {
  const u = trace.usage;
  const ending = trace.ending === "finished" ? "text-ok" : trace.ending === "failed" ? "text-rust" : "text-warn";
  return (
    <section className="mt-4 rounded-[10px] border border-line bg-code px-4 py-3 text-sm">
      <p className="label mb-2 text-muted">{orphan ? "Reply trace (no message was stored)" : "Trace"}</p>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 font-mono text-[0.8rem]">
        <dt className="text-faint">model</dt>
        <dd className="text-ink">{trace.model}</dd>
        <dt className="text-faint">started</dt>
        <dd className="text-ink">{when(trace.started_at)}, took {ms(trace.duration_ms)}</dd>
        <dt className="text-faint">tokens</dt>
        <dd className="text-ink">
          {u.input_tokens} in ({u.cached_input_tokens ?? 0} cached) · {u.output_tokens} out · {u.reasoning_tokens} reasoning
        </dd>
        <dt className="text-faint">cost</dt>
        <dd className="text-ink">{costCell(trace.cost)}</dd>
        <dt className="text-faint">ending</dt>
        <dd className={ending}>
          {trace.ending}
          {trace.error && <span className="text-ink">: {trace.error}</span>}
        </dd>
      </dl>
      {trace.reasoning && (
        <Fold label="Reasoning">
          <Pre>{trace.reasoning}</Pre>
        </Fold>
      )}
      {trace.tools.map((tool) => (
        <ToolView key={tool.id} tool={tool} />
      ))}
    </section>
  );
}

function ToolView({ tool }: { tool: TraceTool }) {
  return (
    <div className="mt-3 border-t border-line pt-3">
      <p className="flex flex-wrap items-baseline gap-x-3 font-mono text-[0.8rem]">
        <span className="text-ink">{tool.name}</span>
        <span className={tool.ok ? "text-ok" : "text-warn"}>{tool.ok ? "ok" : "failed"}</span>
        <span className="text-faint">{ms(tool.duration_ms)}</span>
      </p>
      <p className="mt-1 font-mono text-[0.8rem] break-all text-muted">{JSON.stringify(tool.input)}</p>
      {tool.summary && <p className="mt-1 text-muted">{tool.summary}</p>}
      <Fold label={`Output (${tool.output.length.toLocaleString()} chars)`}>
        <Pre>{tool.output}</Pre>
      </Fold>
    </div>
  );
}

function Fold({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <details className="group mt-2">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 text-muted select-none hover:text-ink [&::-webkit-details-marker]:hidden">
        <IconChevron width={14} height={14} className="transition-transform duration-200 group-open:rotate-90" />
        {label}
      </summary>
      <div className="mt-2">{children}</div>
    </details>
  );
}

const Pre = ({ children }: { children: string }) => (
  <pre className="max-h-96 overflow-auto rounded-[8px] border border-line bg-bg px-3 py-2 font-mono text-[0.78rem] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] text-ink">
    {children}
  </pre>
);
