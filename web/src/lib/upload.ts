import { ApiError } from "./api";
import type { FileRef } from "./types";

const BASE = (process.env.NEXT_PUBLIC_API_URL ?? "").replace(/\/$/, "");
const CHUNK = 8 * 1024 * 1024;

type ChunkResult = FileRef & { offset?: number; complete?: boolean };

// Chunks, so a dropped connection on a phone continues from the last byte
// the server kept, and the bar moves as each piece goes out.
export function uploadProjectFile(file: File, onProgress: (ratio: number) => void, name = file.name): Promise<FileRef> {
  return send(file, name, 0, undefined, onProgress);
}

async function send(file: File, name: string, offset: number, id: string | undefined, onProgress: (ratio: number) => void): Promise<FileRef> {
  while (offset < file.size) {
    const end = Math.min(offset + CHUNK, file.size);
    try {
      const result = await post(file, name, file.slice(offset, end), offset, id, (loaded) => {
        onProgress(file.size === 0 ? 1 : (offset + loaded) / file.size);
      });
      id = result.id;
      offset = result.offset ?? end;
      if (result.complete !== false && result.url) {
        onProgress(1);
        return result;
      }
    } catch (error) {
      if (error instanceof ApiError && error.code === "offset" && error.offset != null && id) {
        offset = error.offset;
        continue;
      }
      throw error;
    }
  }
  throw new ApiError("the upload did not finish", 0);
}

function post(file: File, name: string, slice: Blob, offset: number, id: string | undefined, onLoaded: (loaded: number) => void): Promise<ChunkResult> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `${BASE}/api/uploads`);
    xhr.withCredentials = true;
    xhr.setRequestHeader("content-type", "application/octet-stream");
    xhr.setRequestHeader("x-filename", encodeURIComponent(name));
    xhr.setRequestHeader("x-for", "project");
    xhr.setRequestHeader("x-upload-total", String(file.size));
    xhr.setRequestHeader("x-upload-offset", String(offset));
    if (id) xhr.setRequestHeader("x-upload-id", id);
    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable) onLoaded(event.loaded);
    };
    xhr.onload = () => {
      let body: { error?: string; code?: string | null; offset?: number; id?: string; url?: string; name?: string; media_type?: string; complete?: boolean } = {};
      try {
        body = JSON.parse(xhr.responseText) as typeof body;
      } catch {
        body = {};
      }
      if (xhr.status === 409 && body.code === "offset") {
        reject(new ApiError(body.error ?? "offset", xhr.status, body.code, body.offset ?? null));
        return;
      }
      if (xhr.status < 200 || xhr.status >= 300 || !body.id) {
        reject(new ApiError(body.error ?? "The file could not be uploaded.", xhr.status, body.code ?? null));
        return;
      }
      resolve({
        id: body.id,
        url: body.url ?? "",
        name: body.name ?? name,
        media_type: body.media_type ?? "",
        offset: body.offset,
        complete: body.complete,
      });
    };
    xhr.onerror = () => reject(new ApiError("The file could not be uploaded.", 0));
    xhr.send(slice);
  });
}
