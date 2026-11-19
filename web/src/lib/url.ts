const API = (process.env.NEXT_PUBLIC_API_URL ?? "").replace(/\/$/, "");

// A passage from a project's files is cited by the file's own link on the API,
// or, for a file a browser cannot open at a page, by the text cited.
export const isProjectFile = (url: string) => url.startsWith(`${API}/api/files/`) || url.startsWith(`${API}/api/projects/`);

export function hostOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
}
