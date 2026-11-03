// A passage from a project's files is cited by the file's own link.
export const isProjectFile = (url: string) => url.includes("/api/files/");

export function hostOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
}
