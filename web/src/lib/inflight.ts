/** One shared run of `make` while it is pending, so a second call made before it settles joins it instead of starting another. */
export function joinOrStart<T>(slot: { current: Promise<T> | null }, make: () => Promise<T>): Promise<T> {
  if (slot.current) return slot.current;
  const run = make().finally(() => {
    if (slot.current === run) slot.current = null;
  });
  slot.current = run;
  return run;
}
