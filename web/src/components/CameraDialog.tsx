"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { IconClose } from "./Icons";

type Props = { onShot: (photo: File) => void; onClose: () => void };

// For a computer's webcam. Phones take the native camera through `capture` instead.
export function CameraDialog({ onShot, onClose }: Props) {
  const { t } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  // No camera API at all: an insecure origin, or a browser without one.
  const [error, setError] = useState<string | null>(() =>
    typeof navigator !== "undefined" && !navigator.mediaDevices?.getUserMedia ? t.cameraDenied : null,
  );
  const [ready, setReady] = useState(false);

  useEffect(() => {
    dialog.current?.showModal();
    if (!navigator.mediaDevices?.getUserMedia) return;
    let stream: MediaStream | null = null;
    let gone = false;
    navigator.mediaDevices
      .getUserMedia({ video: { facingMode: "environment", width: { ideal: 1920 } }, audio: false })
      .then((s) => {
        if (gone) return s.getTracks().forEach((track) => track.stop());
        stream = s;
        if (video.current) video.current.srcObject = s;
      })
      .catch(() => setError(t.cameraDenied));
    return () => {
      gone = true;
      stream?.getTracks().forEach((track) => track.stop());
    };
  }, [t]);

  const shoot = () => {
    const v = video.current;
    if (!v?.videoWidth) return;
    const canvas = document.createElement("canvas");
    canvas.width = v.videoWidth;
    canvas.height = v.videoHeight;
    canvas.getContext("2d")?.drawImage(v, 0, 0);
    canvas.toBlob(
      (blob) => {
        if (!blob) return;
        onShot(new File([blob], `photo-${Date.now()}.jpg`, { type: "image/jpeg" }));
        dialog.current?.close();
      },
      "image/jpeg",
      0.92,
    );
  };

  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      onClick={(e) => e.target === dialog.current && dialog.current?.close()}
      aria-labelledby="camera-title"
      className="m-auto w-[calc(100%-2rem)] max-w-xl rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70"
    >
      <div className="flex flex-col gap-3 p-4 sm:p-5">
        <div className="flex items-center justify-between gap-3">
          <h2 id="camera-title" className="kicker">
            {t.takePhoto}
          </h2>
          <button
            type="button"
            onClick={() => dialog.current?.close()}
            aria-label={t.close}
            className="-mr-1.5 grid size-8 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink"
          >
            <IconClose width={16} height={16} />
          </button>
        </div>
        {error ? (
          <p role="alert" className="text-sm text-muted">
            {error}
          </p>
        ) : (
          <video
            ref={video}
            autoPlay
            playsInline
            muted
            onLoadedData={() => setReady(true)}
            className="aspect-[4/3] w-full rounded-[8px] bg-bg object-cover"
          />
        )}
        <button
          type="button"
          onClick={shoot}
          disabled={!ready || !!error}
          className="self-center rounded-[8px] bg-person px-5 py-2 text-sm font-medium text-bg transition active:scale-[0.98] disabled:bg-inset disabled:text-faint"
        >
          {t.shutter}
        </button>
      </div>
    </dialog>
  );
}
