// The "what is new" notes, by release. deploy/release.sh refuses a release
// with none (web/scripts/check-changelog.mjs).
export type Changelog = Record<string, string[]>;

// The note to show this person now, or null. A release without an entry shows
// nothing, so an old note can never linger.
export function releaseNews(changelog: Changelog, version: string, seen: string[]): string[] | null {
  if (!Object.hasOwn(changelog, version) || seen.includes(version)) return null;
  return changelog[version].length ? changelog[version] : null;
}

// A copy in the browser, for when saving to the server fails.
export const newsKey = (user: string, version: string) => `dancho.release-seen.${user}.${version}`;

type Store = Pick<Storage, "getItem" | "setItem">;

export function seenHere(store: () => Store, user: string, version: string): boolean {
  try {
    return store().getItem(newsKey(user, version)) !== null;
  } catch {
    return false;
  }
}

export function markSeenHere(store: () => Store, user: string, version: string) {
  try {
    store().setItem(newsKey(user, version), "1");
  } catch {
    // Private windows may refuse storage; the server still remembers.
  }
}
