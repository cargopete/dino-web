"use client";

import { useEffect, useState } from "react";
import { api } from "@/lib/api";

const WEB = { version: process.env.NEXT_PUBLIC_VERSION ?? "", commit: process.env.NEXT_PUBLIC_COMMIT ?? "" };

const tag = (r: { version?: string; commit?: string }) => [r.version && `v${r.version}`, r.commit].filter(Boolean).join(" · ");

type Release = { version?: string; commit?: string };

// The API's release, asked again whenever the page comes back into view, so a
// phone left open for days still notices a new one. `stale` means this page
// is older than the server: a reload gets the new one.
export function useRelease() {
  const [server, setServer] = useState<Release | null>(null);
  useEffect(() => {
    const ask = () => api.health().then(setServer, () => {});
    ask();
    const onShow = () => document.visibilityState === "visible" && ask();
    document.addEventListener("visibilitychange", onShow);
    return () => document.removeEventListener("visibilitychange", onShow);
  }, []);
  const stale = !!server && (server.version !== WEB.version || server.commit !== WEB.commit);
  return { server, stale };
}

// One line while the page and the API are the same release; both when they differ.
export function Version({ server, stale }: { server: Release | null; stale: boolean }) {
  return (
    <p className="label text-muted select-all" title="Dino Web release">
      {stale && server ? `web ${tag(WEB)} · api ${tag(server)}` : tag(WEB)}
    </p>
  );
}
