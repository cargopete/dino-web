"use client";

import { useCallback, useEffect, useState } from "react";
import { api } from "./api";
import type { Model } from "./types";

const KEY = "dancho.model";
const SECOND_KEY = "dancho.compare-model";

function stored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function remember(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {}
}

// An empty list (an older server, or a failed fetch) hides the picker and sends no model.
export function useModels() {
  const [list, setList] = useState<Model[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);
  const [chosenSecond, setChosenSecond] = useState<string | null>(null);

  useEffect(() => {
    api.models().then(
      (models) => {
        setList(models);
        setChosen(stored(KEY));
        setChosenSecond(stored(SECOND_KEY));
      },
      () => {},
    );
  }, []);

  // `keep: false` is for the switch photos force, which should not outlive the page.
  const choose = useCallback((key: string, keep = true) => {
    setChosen(key);
    if (keep) remember(KEY, key);
  }, []);

  const chooseSecond = useCallback((key: string, keep = true) => {
    setChosenSecond(key);
    if (keep) remember(SECOND_KEY, key);
  }, []);

  const current = list.find((m) => m.key === chosen) ?? list.find((m) => m.default) ?? list[0];
  const vision = list.find((m) => m.vision && m.default) ?? list.find((m) => m.vision);
  // The comparison's other model is never the first one.
  const others = list.filter((m) => m.key !== current?.key);
  const second = others.find((m) => m.key === chosenSecond) ?? others.find((m) => m.default) ?? others[0];
  return { list, current, vision, choose, others, second, chooseSecond };
}

export type Models = ReturnType<typeof useModels>;
