"use client";

import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import { remembered, startingModel } from "./modelPick";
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
        setChosen(startingModel(models, stored())?.key ?? null);
      },
      () => {},
    );
  }, []);

  const choose = useCallback(
    (key: string) => {
      setChosen(key);
      if (!remembered(list.find((m) => m.key === key))) return;
      try {
        localStorage.setItem(KEY, key);
      } catch {}
    },
    [list],
  );

  // Ultra stays on for the chat it was picked in, not the next one.
  const fresh = useCallback(() => setChosen(startingModel(list, stored())?.key ?? null), [list]);

  const current = list.find((m) => m.key === chosen) ?? list.find((m) => m.default) ?? list[0];
  return { list, current, choose, fresh };
}

export type Models = ReturnType<typeof useModels>;
