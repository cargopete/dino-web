export const MAX_FILE_BYTES = 10 * 1024 * 1024;

export type FileKind = "PDF" | "DOCX" | "PPTX";

const TYPES: Record<string, FileKind> = {
  "application/pdf": "PDF",
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document": "DOCX",
  "application/vnd.openxmlformats-officedocument.presentationml.presentation": "PPTX",
};

// Browsers often give an empty type for .docx, so the extension decides then.
export function kindOf(mediaType: string, name: string): FileKind | null {
  if (TYPES[mediaType]) return TYPES[mediaType];
  const ext = name.toLowerCase().split(".").pop() ?? "";
  return ext === "pdf" || ext === "docx" || ext === "pptx" ? (ext.toUpperCase() as FileKind) : null;
}
