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
    background_color: "#110A0D",
    theme_color: "#110A0D",
    icons: [
      { src: "/icon-192-v2.png", sizes: "192x192", type: "image/png", purpose: "any" },
      { src: "/icon-512-v2.png", sizes: "512x512", type: "image/png", purpose: "any" },
      { src: "/icon-maskable-512-v2.png", sizes: "512x512", type: "image/png", purpose: "maskable" },
    ],
  };
}
