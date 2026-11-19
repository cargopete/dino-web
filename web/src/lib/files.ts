export const MAX_FILE_BYTES = 10 * 1024 * 1024;
/** A project file, matching the server. Chat attachments stay at `MAX_FILE_BYTES`. */
export const MAX_PROJECT_FILE_BYTES = 512 * 1024 * 1024;

export type FileKind = "PDF" | "DOCX" | "PPTX" | "XLSX" | "XLS" | "ODS" | "CSV" | "ODT" | "ODP" | "EPUB" | "RTF" | "TXT" | "MD" | "HTML" | "DOC" | "PPT";

const TYPES: Record<string, FileKind> = {
  "application/pdf": "PDF",
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document": "DOCX",
  "application/vnd.openxmlformats-officedocument.presentationml.presentation": "PPTX",
  "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet": "XLSX",
  "application/vnd.ms-excel": "XLS",
  "application/vnd.oasis.opendocument.spreadsheet": "ODS",
  "text/csv": "CSV",
  "application/vnd.oasis.opendocument.text": "ODT",
  "application/vnd.oasis.opendocument.presentation": "ODP",
  "application/epub+zip": "EPUB",
  "application/rtf": "RTF",
  "text/rtf": "RTF",
  "text/plain": "TXT",
  "text/markdown": "MD",
  "text/html": "HTML",
  "application/msword": "DOC",
  "application/vnd.ms-powerpoint": "PPT",
};

// Names that mean the same kind as another.
const ALIASES: Record<string, FileKind> = { htm: "HTML", markdown: "MD", text: "TXT" };

const EXTENSIONS = new Set(["pdf", "docx", "pptx", "xlsx", "xls", "ods", "csv", "odt", "odp", "epub", "rtf", "txt", "md", "html", "doc", "ppt"]);

/** Photos a project reads by OCR: a handout, a whiteboard, a page of notes. */
export const PHOTO_TYPES = ["image/jpeg", "image/png", "image/webp"];
export const isPhoto = (file: File) => PHOTO_TYPES.includes(file.type);

/** Lecture recordings a project transcribes. Chats do not take them. */
const RECORDINGS = ["mp3", "m4a", "wav", "ogg", "opus", "flac", "aac", "webm", "mp4"];
export const RECORDING_ACCEPT = ["audio/*", "video/mp4", ...RECORDINGS.map((ext) => `.${ext}`)].join(",");
export const isRecording = (file: File) =>
  file.type.startsWith("audio/") || file.type === "video/mp4" || RECORDINGS.includes(file.name.toLowerCase().split(".").pop() ?? "");

/** What the file picker offers for documents the server reads. */
export const DOCUMENT_ACCEPT = [...[...EXTENSIONS, ...Object.keys(ALIASES)].map((ext) => `.${ext}`), ...Object.keys(TYPES)].join(",");

// Browsers often give an empty type for Office files, so the extension decides then.
export function kindOf(mediaType: string, name: string): FileKind | null {
  if (TYPES[mediaType]) return TYPES[mediaType];
  const ext = name.toLowerCase().split(".").pop() ?? "";
  if (ALIASES[ext]) return ALIASES[ext];
  return EXTENSIONS.has(ext) ? (ext.toUpperCase() as FileKind) : null;
}
