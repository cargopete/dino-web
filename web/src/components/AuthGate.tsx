"use client";

import { useCallback, useEffect, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Me } from "@/lib/types";
import { ChatApp } from "./ChatApp";
import { DinoMark } from "./DinoMark";
import { LangToggle } from "./LangToggle";

type State = { kind: "loading" } | { kind: "out" } | { kind: "in"; me: Me } | { kind: "down"; tries: number };

/** Tries, two seconds apart, before an unreachable server is shown as down: a release restarts it in about five. */
const WAKE_TRIES = 45;

export function AuthGate() {
  const { t } = useI18n();
  const [state, setState] = useState<State>({ kind: "loading" });

  const refresh = useCallback(async () => {
    try {
      setState({ kind: "in", me: await api.me() });
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) setState({ kind: "out" });
      else setState((s) => ({ kind: "down", tries: s.kind === "down" ? s.tries + 1 : 1 }));
    }
  }, []);

  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- first load of who is signed in
    void refresh();
    api.renewSession();
  }, [refresh]);

  const deleteAccount = async () => {
    if (!window.confirm(t.confirmDeleteAccount)) return;
    try {
      await api.deleteAccount();
      setState({ kind: "out" });
    } catch (e) {
      window.alert(`${t.deleteAccountFailed}: ${(e as Error).message}`);
    }
  };

  // An unreachable server is not a sign-out: keep asking, and keep the sign-in form away (#388).
  useEffect(() => {
    if (state.kind !== "down" || state.tries >= WAKE_TRIES) return;
    const timer = window.setTimeout(() => void refresh(), 2000);
    return () => window.clearTimeout(timer);
  }, [state, refresh]);

  if (state.kind === "loading") return <Loader />;
  if (state.kind === "down" && state.tries < WAKE_TRIES) return <Loader note={t.apiWaking} />;
  if (state.kind === "in" && state.me.must_change_password) {
    return <NewPassword username={state.me.username} onChange={(me) => setState({ kind: "in", me })} />;
  }
  if (state.kind === "in" && state.me.consent !== "accepted") {
    return <Consent me={state.me} onChange={(me) => setState({ kind: "in", me })} onDeleteAccount={deleteAccount} />;
  }
  if (state.kind === "in") {
    return (
      <ChatApp
        me={state.me}
        onUsage={refresh}
        onSignOut={async () => {
          try {
            await api.logout();
          } catch {}
          setState({ kind: "out" });
        }}
        onDeleteAccount={deleteAccount}
      />
    );
  }
  return <SignIn down={state.kind === "down"} onSignedIn={(me) => setState({ kind: "in", me })} />;
}

function Screen({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex min-h-dvh flex-col">
      <header className="flex h-14 items-center justify-between border-b border-line px-4 sm:px-6">
        <span className="flex items-center gap-2 font-mono text-sm font-medium tracking-[0.04em] text-ink">
          <DinoMark size={28} />
          <span>
            dino web<span className="text-person">.</span>
          </span>
        </span>
        <LangToggle />
      </header>
      <main className="rise mx-auto flex w-full max-w-md flex-1 flex-col justify-start px-4 py-8 sm:justify-center sm:px-6 sm:py-12">{children}</main>
    </div>
  );
}

const CONTACT = process.env.NEXT_PUBLIC_CONTACT_EMAIL;

function Consent({ me, onChange, onDeleteAccount }: { me: Me; onChange: (me: Me) => void; onDeleteAccount: () => void }) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const answer = async (accept: boolean) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      onChange(await api.consent(accept));
    } catch (e) {
      setError(e instanceof ApiError ? e.message : t.serverDown);
    } finally {
      setBusy(false);
    }
  };

  const primary = "rounded-[8px] bg-person px-4 py-2.5 font-medium text-bg transition active:scale-[0.98] disabled:opacity-60";
  const secondary =
    "rounded-[8px] border border-line-hi px-4 py-2.5 font-medium text-ink transition hover:border-accent hover:text-accent active:scale-[0.98] disabled:opacity-60";

  return (
    <Screen>
      <p className="kicker mb-3">{t.privacy}</p>
      <h1 className="text-[clamp(1.9rem,5vw,2.6rem)] leading-[1.1] font-semibold tracking-[-0.03em]">{t.consentLead}</h1>
      <p className="mt-4 text-muted">{t.consentBody}</p>
      {CONTACT && (
        <p className="mt-3 text-sm text-muted">{t.contact(CONTACT)}</p>
      )}
      {me.consent === "declined" && (
        <p className="mt-6 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm text-ink">{t.declined}</p>
      )}
      <div className="mt-8 grid grid-cols-2 gap-3">
        <button type="button" disabled={busy} onClick={() => void answer(true)} className={primary}>
          {t.accept}
        </button>
        {me.consent === "declined" ? (
          <button type="button" disabled={busy} onClick={onDeleteAccount} className={secondary}>
            {t.deleteAccount}
          </button>
        ) : (
          <button type="button" disabled={busy} onClick={() => void answer(false)} className={secondary}>
            {t.decline}
          </button>
        )}
      </div>
      {error && (
        <p role="alert" className="mt-5 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm text-ink">
          {error}
        </p>
      )}
    </Screen>
  );
}

// After the admin reset the password: the person signed in with the temporary one.
function NewPassword({ username, onChange }: { username: string | null; onChange: (me: Me) => void }) {
  const { t } = useI18n();
  const [current, setCurrent] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      onChange(await api.changePassword(current, password));
    } catch (e) {
      if (e instanceof ApiError && e.code) setError(t.authErrors[e.code] ?? e.message);
      else setError(e instanceof ApiError ? e.message : t.serverDown);
    } finally {
      setBusy(false);
    }
  };

  const field =
    "w-full rounded-[8px] border border-line-hi bg-elev px-3.5 py-2.5 text-ink outline-none placeholder:text-faint focus:border-accent";

  return (
    <Screen>
      <p className="kicker mb-3">{t.account}</p>
      <h1 className="text-[clamp(1.9rem,5vw,2.6rem)] leading-[1.1] font-semibold tracking-[-0.03em]">{t.newPasswordTitle}</h1>
      <p className="mt-4 text-muted">{t.newPasswordBody}</p>
      <form
        className="mt-8 flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {/* Tells a password manager which saved login the new password replaces. */}
        <input type="text" name="username" value={username ?? ""} autoComplete="username" readOnly hidden />
        <label className="flex flex-col gap-1.5">
          <span className="text-sm text-muted">{t.currentPassword}</span>
          <input
            className={field}
            name="current-password"
            type="password"
            value={current}
            onChange={(e) => setCurrent(e.target.value)}
            autoComplete="current-password"
            required
          />
        </label>
        <label className="flex flex-col gap-1.5">
          <span className="text-sm text-muted">{t.newPassword}</span>
          <input
            className={field}
            name="new-password"
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete="new-password"
            minLength={8}
            required
          />
        </label>
        <button
          type="submit"
          disabled={busy}
          className="mt-2 rounded-[8px] bg-person px-4 py-2.5 font-medium text-bg transition active:scale-[0.98] disabled:opacity-60"
        >
          {t.savePassword}
        </button>
      </form>
      {error && (
        <p role="alert" className="mt-5 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm text-ink">
          {error}
        </p>
      )}
    </Screen>
  );
}

type Mode = "signIn" | "create" | "forgot";

const field =
  "w-full rounded-[8px] border border-line-hi bg-elev px-3.5 py-2.5 text-ink outline-none placeholder:text-faint focus:border-accent";
const primary =
  "mt-2 rounded-[8px] bg-person px-4 py-2.5 font-medium text-bg transition active:scale-[0.98] disabled:opacity-60";
const quiet = "w-fit text-sm text-muted underline-offset-4 hover:text-ink hover:underline";
const secondary =
  "rounded-[8px] border border-line-hi px-4 py-2.5 font-medium text-ink transition hover:border-accent hover:text-accent active:scale-[0.98]";

function SignIn({ down, onSignedIn }: { down: boolean; onSignedIn: (me: Me) => void }) {
  const { t } = useI18n();
  const [mode, setMode] = useState<Mode>("signIn");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [town, setTown] = useState("");
  const [needsCode, setNeedsCode] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const me = mode === "signIn" ? await api.login(username, password) : await api.register(username, password, code, town);
      api.renewSession();
      onSignedIn(me);
    } catch (e) {
      if (e instanceof ApiError && e.code) {
        if (e.code === "bad_code") setNeedsCode(true);
        setError(t.authErrors[e.code] ?? e.message);
      } else {
        setError(e instanceof ApiError ? e.message : t.serverDown);
      }
    } finally {
      setBusy(false);
    }
  };

  const switchTo = (next: Mode) => {
    setMode(next);
    setError(null);
  };

  if (mode === "forgot") return <Forgot initial={username} onBack={() => switchTo("signIn")} />;

  return (
    <Screen>
      <DinoMark className="mb-6" />
      <h1 className="text-[clamp(1.9rem,5vw,2.6rem)] leading-[1.1] font-semibold tracking-[-0.03em]">{t.heroTitle}</h1>
      <p className="mt-4 text-muted">{t.signInBody}</p>
      {/* What can be asked once signed in, so a first visit shows more than a form. */}
      <ul aria-label={t.examplesLabel} className="mt-5 flex flex-wrap gap-2">
        {t.examples.slice(0, 3).map((e) => (
          <li key={e.kicker} className="rounded-[10px] border border-line bg-elev px-3 py-1.5 text-sm leading-snug text-muted">
            {e.prompt}
          </li>
        ))}
      </ul>
      {/* A real form with named fields, so browsers and phones offer to save and fill the password. */}
      <form
        method="post"
        action=""
        className="mt-8 flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <label className="flex flex-col gap-1.5">
          <span className="text-sm text-muted">{t.username}</span>
          <input
            className={field}
            id="username"
            name="username"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            autoComplete="username"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            required
          />
        </label>
        <label className="flex flex-col gap-1.5">
          <span className="text-sm text-muted">{t.password}</span>
          <input
            className={field}
            id={mode === "signIn" ? "current-password" : "new-password"}
            name="password"
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete={mode === "signIn" ? "current-password" : "new-password"}
            minLength={mode === "create" ? 8 : undefined}
            required
          />
        </label>
        {mode === "create" && (
          <label className="flex flex-col gap-1.5">
            <span className="text-sm text-muted">{t.town}</span>
            <input
              className={field}
              name="town"
              value={town}
              onChange={(e) => setTown(e.target.value)}
              autoComplete="address-level2"
              maxLength={60}
            />
            <span className="text-xs text-faint">{t.townWhy}</span>
          </label>
        )}
        {mode === "create" && needsCode && (
          <label className="flex flex-col gap-1.5">
            <span className="text-sm text-muted">{t.signupCode}</span>
            <input className={field} name="code" value={code} onChange={(e) => setCode(e.target.value)} autoComplete="off" />
          </label>
        )}
        <button type="submit" disabled={busy} className={primary}>
          {mode === "signIn" ? t.signIn : t.createAccount}
        </button>
      </form>
      <div className="mt-3 flex flex-col gap-3">
        <button type="button" onClick={() => switchTo(mode === "signIn" ? "create" : "signIn")} className={secondary}>
          {mode === "signIn" ? t.toCreate : t.toSignIn}
        </button>
        {mode === "signIn" && (
          <button type="button" onClick={() => switchTo("forgot")} className={quiet}>
            {t.forgot}
          </button>
        )}
      </div>
      {(error || down) && (
        <p role="alert" className="mt-5 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm text-ink">
          {error ?? t.serverDown}
        </p>
      )}
    </Screen>
  );
}

// Goes to the admin, who sets a temporary password. The answer is the same
// whether or not the name exists.
function Forgot({ initial, onBack }: { initial: string; onBack: () => void }) {
  const { t } = useI18n();
  const [username, setUsername] = useState(initial);
  const [note, setNote] = useState("");
  const [sent, setSent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await api.forgot(username, note);
      setSent(true);
    } catch (e) {
      if (e instanceof ApiError && e.code) setError(t.authErrors[e.code] ?? e.message);
      else setError(e instanceof ApiError ? e.message : t.serverDown);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Screen>
      <p className="kicker mb-3">{t.account}</p>
      <h1 className="text-[clamp(1.9rem,5vw,2.6rem)] leading-[1.1] font-semibold tracking-[-0.03em]">{t.forgotTitle}</h1>
      {sent ? (
        <p role="status" className="mt-6 rounded-[10px] border border-line bg-elev px-3.5 py-2.5 text-ink">
          {t.forgotSent}
        </p>
      ) : (
        <>
          <p className="mt-4 text-muted">{t.forgotBody}</p>
          <form
            className="mt-8 flex flex-col gap-3"
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <label className="flex flex-col gap-1.5">
              <span className="text-sm text-muted">{t.username}</span>
              <input
                className={field}
                name="username"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                required
              />
            </label>
            <label className="flex flex-col gap-1.5">
              <span className="text-sm text-muted">{t.forgotNote}</span>
              <input className={field} name="note" value={note} onChange={(e) => setNote(e.target.value)} autoComplete="tel" maxLength={200} />
              <span className="text-xs text-faint">{t.forgotNoteHint}</span>
            </label>
            <button type="submit" disabled={busy} className={primary}>
              {t.forgotSend}
            </button>
          </form>
        </>
      )}
      <button type="button" onClick={onBack} className={`${quiet} mt-4`}>
        {t.toSignIn}
      </button>
      {error && (
        <p role="alert" className="mt-5 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm text-ink">
          {error}
        </p>
      )}
    </Screen>
  );
}

function Loader({ note }: { note?: string }) {
  return (
    <div className="grid h-dvh place-items-center" role="status" aria-busy="true" aria-label={note ?? "Loading"}>
      <div className="flex flex-col items-center gap-5">
        <DinoMark size={72} />
        <span className="spinner" aria-hidden="true" />
        <span className="font-mono text-base font-medium tracking-[0.04em] text-ink">
          dino web<span className="text-person">.</span>
        </span>
        {note && <span className="text-sm text-muted">{note}</span>}
      </div>
    </div>
  );
}
