const LONG_SIDE = 1600;

export class Unreadable extends Error {}

type Decoded = { source: CanvasImageSource; width: number; height: number; close?: () => void };

async function decode(file: Blob): Promise<Decoded> {
  if (typeof createImageBitmap === "function") {
    try {
      const b = await createImageBitmap(file, { imageOrientation: "from-image" });
      return { source: b, width: b.width, height: b.height, close: () => b.close() };
    } catch {}
  }
  // <img> applies EXIF orientation itself in every current browser.
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    return { source: img, width: img.naturalWidth, height: img.naturalHeight };
  } catch {
    throw new Unreadable();
  } finally {
    URL.revokeObjectURL(url);
  }
}

export async function toJpeg(file: Blob): Promise<Blob> {
  const img = await decode(file);
  const scale = Math.min(1, LONG_SIDE / Math.max(img.width, img.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(img.width * scale);
  canvas.height = Math.round(img.height * scale);
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Unreadable();
  // JPEG has no alpha; transparent PNGs would otherwise turn black.
  ctx.fillStyle = "#fff";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(img.source, 0, 0, canvas.width, canvas.height);
  img.close?.();
  return new Promise((resolve, reject) =>
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Unreadable())), "image/jpeg", 0.85),
  );
}
