// Safari caps a cookie at seven days when the host that set it is on another
// network from the site, as api.dino-web.online is. The same renewal passed back
// from this site's own host keeps its full month.
const API = (process.env.NEXT_PUBLIC_API_URL || process.env.DANCHO_API_URL || "http://127.0.0.1:8787").replace(/\/$/, "");
const SESSION = "dancho_session";

export async function POST(request: Request) {
  const session = request.headers
    .get("cookie")
    ?.split(";")
    .map((pair) => pair.trim())
    .find((pair) => pair.startsWith(`${SESSION}=`));
  if (!session) return new Response(null, { status: 401 });
  const res = await fetch(`${API}/api/me`, {
    headers: { cookie: session },
    cache: "no-store",
    signal: AbortSignal.timeout(8000),
  }).catch(() => null);
  const headers = new Headers({ "cache-control": "no-store" });
  for (const cookie of res?.headers.getSetCookie() ?? []) headers.append("set-cookie", cookie);
  return new Response(null, { status: res?.ok ? 204 : (res?.status ?? 502), headers });
}
