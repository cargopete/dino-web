"use client";

import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { Model } from "./types";

const KEY = "dancho.model";

function stored(): string | null {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}

// An empty list (an older server, or a failed fetch) hides the picker and sends no model.
export function useModels() {
  const [list, setList] = useState<Model[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);

  useEffect(() => {
    api.models().then(
      (models) => {
        setList(models);
        setChosen(stored());
      },
      () => {},
    );
  }, []);

  // `remember: false` is for the switch photos force, which should not outlive the page.
  const choose = useCallback((key: string, remember = true) => {
    setChosen(key);
    if (!remember) return;
    try {
      localStorage.setItem(KEY, key);
    } catch {}
  }, []);

  const current = list.find((m) => m.key === chosen) ?? list.find((m) => m.default) ?? list[0];
  const vision = list.find((m) => m.vision && m.default) ?? list.find((m) => m.vision);
  return { list, current, vision, choose };
}

export type Models = ReturnType<typeof useModels>;
