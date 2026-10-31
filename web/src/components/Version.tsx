"use client";

import { useEffect, useState } from "react";
import { api } from "@/lib/api";

const WEB = { version: process.env.NEXT_PUBLIC_VERSION ?? "", commit: process.env.NEXT_PUBLIC_COMMIT ?? "" };

const tag = (r: { version?: string; commit?: string }) => [r.version && `v${r.version}`, r.commit].filter(Boolean).join(" · ");

// One line while the page and the API are the same release; both when they differ.
export function Version() {
  const [server, setServer] = useState<{ version?: string; commit?: string } | null>(null);
  useEffect(() => {
    api.health().then(setServer, () => {});
  }, []);
  const same = !server || (server.version === WEB.version && server.commit === WEB.commit);
  return (
    <p className="label text-faint select-all" title="dancho release">
      {same ? tag(WEB) : `web ${tag(WEB)} · api ${tag(server)}`}
    </p>
  );
}
