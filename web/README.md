# dancho web: frontend

Next.js (App Router) client for `dancho-web-server`. It holds no secrets and talks
only to the server's `/api`, as specified in `docs/rfcs/RFC-0001-architecture.md`.

## Run against the mock

```sh
npm install
node scripts/mock-server.mjs   # in-memory /api on 127.0.0.1:8787
npm run dev                    # http://localhost:3000
```

The mock streams a canned reply: reasoning, a `web_search`, two `web_fetch` calls
(one refused), sources, Markdown with `[n](url)` citations, a title, `done`. Put
`fail` in a prompt to get an `error` event mid-reply, `slow` to halve the pace.

## Run against the real server

Start `dancho-web-server` on `127.0.0.1:8787` and run `npm run dev`. To point the
rewrite elsewhere:

```sh
DANCHO_API_URL=http://10.0.0.5:8787 npm run dev
```

`DANCHO_API_URL` is read by `next.config.ts` when the server starts. It is not
exposed to the browser.

## Streaming

The browser POSTs to `/api/chats/{id}/messages` and reads the SSE body with
`fetch` and a small parser (`src/lib/sse.ts`), since `EventSource` cannot POST.
The Next rewrite proxy passes the stream through unbuffered in both `next dev`
and `next start` (measured: chunk arrival times through `:3000` match the
backend's to the millisecond). If a proxy in front of it ever does buffer, call
the backend directly instead:

```sh
NEXT_PUBLIC_API_URL=http://127.0.0.1:8787 npm run dev
```

That is cross-origin, so the server must then send CORS headers.

## Checks

```sh
npm run lint
npm run build
```

## Layout

```
scripts/mock-server.mjs   contract mock
src/app/                  layout, page, global styles (cargopete palette)
src/components/           ChatApp shell, Sidebar, Thread, TurnView, ToolRow, Sources, Composer
src/lib/api.ts            REST calls and the message stream
src/lib/sse.ts            SSE parser
src/lib/thread.ts         stream events folded into displayable turns
src/lib/useChats.ts       chat list, selection, sending, stop
```
