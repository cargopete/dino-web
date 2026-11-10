"use client";

import { useCallback, useEffect, useState } from "react";
import { TEXT_SIZE_KEY as KEY } from "./textSizeScript";

export type TextSize = "small" | "normal" | "large";

export const TEXT_SIZES: TextSize[] = ["small", "normal", "large"];

function stored(): TextSize {
  try {
    const v = localStorage.getItem(KEY);
    if (v === "small" || v === "large") return v;
  } catch {}
  return "normal";
}

function apply(size: TextSize) {
  if (size === "normal") delete document.documentElement.dataset.textSize;
  else document.documentElement.dataset.textSize = size;
}

export function useTextSize(): [TextSize, (size: TextSize) => void] {
  const [size, setState] = useState<TextSize>("normal");

  useEffect(() => {
    // Read after mount: the page is prerendered, and storage only exists here.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setState(stored());
  }, []);

  const set = useCallback((next: TextSize) => {
    setState(next);
    apply(next);
    try {
      localStorage.setItem(KEY, next);
    } catch {}
  }, []);

  return [size, set];
}
