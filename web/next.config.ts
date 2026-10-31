import { execSync } from "node:child_process";
import { readFileSync } from "node:fs";
import type { NextConfig } from "next";

// Vercel builds an upload with no git history, so the deploy script passes
// both as build env; a local build reads them itself.
function local(read: () => string): string {
  try {
    return read().trim();
  } catch {
    return "";
  }
}
const version = process.env.NEXT_PUBLIC_VERSION || local(() => readFileSync("../VERSION", "utf8"));
const commit = process.env.NEXT_PUBLIC_COMMIT || local(() => execSync("git rev-parse --short=7 HEAD").toString());

const api = (process.env.DANCHO_API_URL ?? "http://127.0.0.1:8787").replace(/\/$/, "");

const nextConfig: NextConfig = {
  env: { NEXT_PUBLIC_VERSION: version, NEXT_PUBLIC_COMMIT: commit },
  cacheComponents: true,
  partialPrefetching: true,
  turbopack: {
    rules: {
      "*.css": {
        loaders: ["@tailwindcss/turbopack"],
        as: "*.css",
      },
    },
  },
  async rewrites() {
    return [{ source: "/api/:path*", destination: `${api}/api/:path*` }];
  },
};

export default nextConfig;
