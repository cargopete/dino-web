/* eslint-disable @next/next/no-img-element -- a fixed static file, which next/image would only resize again */

// Dino holding his tablet, from the brand artwork. Decorative: the wordmark or heading beside it names the app.
export function DinoMark({ size = 96, className = "" }: { size?: number; className?: string }) {
  return (
    <img
      src="/dino-128.png"
      srcSet="/dino-128.png 1x, /dino-256.png 2x"
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
      draggable={false}
      className={`select-none ${className}`}
    />
  );
}
