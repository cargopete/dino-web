import type { MetadataRoute } from "next";

export default function manifest(): MetadataRoute.Manifest {
  return {
    name: "Dino Web",
    short_name: "Dino Web",
    description: "Dino: a chat assistant that searches the web and reads the pages it finds.",
    id: "/",
    start_url: "/",
    scope: "/",
    display: "standalone",
    background_color: "#14121a",
    theme_color: "#14121a",
    icons: [
      { src: "/icon-192.png", sizes: "192x192", type: "image/png", purpose: "any" },
      { src: "/icon-512.png", sizes: "512x512", type: "image/png", purpose: "any" },
      { src: "/icon-maskable-512.png", sizes: "512x512", type: "image/png", purpose: "maskable" },
    ],
  };
}
