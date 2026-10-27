// A stand-in for dancho-web-server that speaks RFC-0001's /api, in memory.
// Prompts containing "fail" end in an error event; "slow" doubles the delays.
import http from "node:http";
import { randomUUID } from "node:crypto";

const PORT = Number(process.env.PORT ?? 8787);
const chats = new Map();

const now = () => new Date().toISOString();
const summary = (c) => ({ id: c.id, title: c.title, updated_at: c.updated_at });

function json(res, status, body) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(body === undefined ? undefined : JSON.stringify(body));
}

async function readJson(req) {
  let raw = "";
  for await (const chunk of req) raw += chunk;
  return raw ? JSON.parse(raw) : {};
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const SOURCES = [
  {
    title: "Lisbon travel guide",
    url: "https://www.lonelyplanet.com/portugal/lisbon",
    snippet: "Lisbon's hilltop neighbourhoods, trams and miradouros.",
  },
  {
    title: "Pastéis de Belém, history of the custard tart",
    url: "https://pasteisdebelem.pt/en/",
    snippet: "The original recipe, made since 1837.",
  },
  {
    title: "Lisbon - Wikipedia",
    url: "https://en.wikipedia.org/wiki/Lisbon",
    snippet: "Lisbon is the capital and largest city of Portugal.",
  },
];

function replyFor(prompt) {
  const [a, b, c] = SOURCES;
  return [
    `Here is what I found for **${prompt.slice(0, 60)}**.\n\n`,
    "## Short answer\n\n",
    `Lisbon rewards a slow pace: walk Alfama in the morning, ride tram 28 before the crowds [1](${a.url}), `,
    `and leave an afternoon for Belém, where the custard tarts have been baked since 1837 [2](${b.url}).\n\n`,
    "## A three-day outline\n\n",
    "| Day | Morning | Afternoon |\n|---|---|---|\n",
    "| 1 | Alfama, Castelo | Baixa, Chiado |\n",
    "| 2 | Belém | LX Factory |\n",
    "| 3 | Sintra by train | Back for dinner in Bairro Alto |\n\n",
    "- Buy a *Viva Viagem* card for trams and trains.\n",
    "- Hills are steep; wear proper shoes.\n\n",
    `The city sits on seven hills along the Tagus [3](${c.url}), so the \`miradouros\` are worth the climb.`,
  ];
}

async function stream(req, res, chat) {
  const body = await readJson(req);
  const content = String(body.content ?? "").trim();
  if (!content) return json(res, 400, { error: "content is empty" });

  res.writeHead(200, {
    "content-type": "text/event-stream",
    "cache-control": "no-cache, no-transform",
    connection: "keep-alive",
    "x-accel-buffering": "no",
  });
  let closed = false;
  res.on("close", () => (closed = true));
  const send = (event, data) => {
    if (!closed) res.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
  };
  const slow = /slow/i.test(content) ? 2 : 1;
  const wait = (ms) => sleep(ms * slow);

  const user = { id: randomUUID(), role: "user", content, sources: [], created_at: now() };
  chat.messages.push(user);
  send("user", user);

  await wait(300);
  send("reasoning", { text: "The user wants practical guidance. " });
  await wait(250);
  send("reasoning", { text: "A search will give current sources to cite." });

  const searchId = randomUUID();
  await wait(300);
  send("tool", { id: searchId, name: "web_search", input: { query: content.slice(0, 80) } });
  await wait(900);
  send("tool_done", { id: searchId, ok: true, summary: `${SOURCES.length} results` });
  send("sources", { sources: SOURCES });

  const fetchId = randomUUID();
  send("tool", { id: fetchId, name: "web_fetch", input: { url: SOURCES[0].url } });
  await wait(700);
  send("tool_done", { id: fetchId, ok: true, summary: "12.4 KB of text" });

  const deadId = randomUUID();
  send("tool", { id: deadId, name: "web_fetch", input: { url: "http://10.0.0.7/admin" } });
  await wait(300);
  send("tool_done", { id: deadId, ok: false, summary: "refused: host resolves to a private address" });

  let text = "";
  const chunks = replyFor(content);
  const fail = /fail/i.test(content);
  for (const [i, chunk] of chunks.entries()) {
    if (closed) return;
    if (fail && i === 5) {
      send("error", { message: "upstream model returned 529: overloaded" });
      return res.end();
    }
    // Split into small pieces so the UI sees many text events.
    for (const piece of chunk.match(/.{1,18}/gs) ?? []) {
      await wait(35);
      text += piece;
      send("text", { text: piece });
    }
  }

  if (chat.title === "New chat") {
    chat.title = content.length > 40 ? `${content.slice(0, 40).trimEnd()}...` : content;
    send("title", { title: chat.title });
  }
  const reply = { id: randomUUID(), role: "assistant", content: text, sources: SOURCES, created_at: now() };
  chat.messages.push(reply);
  chat.updated_at = now();
  send("done", reply);
  res.end();
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://localhost");
  const parts = url.pathname.split("/").filter(Boolean);
  try {
    if (parts[0] !== "api") return json(res, 404, { error: "not found" });
    if (parts[1] === "health") return json(res, 200, { ok: true });
    if (parts[1] !== "chats") return json(res, 404, { error: "not found" });

    if (parts.length === 2) {
      if (req.method === "GET") {
        const list = [...chats.values()].sort((a, b) => b.updated_at.localeCompare(a.updated_at));
        return json(res, 200, list.map(summary));
      }
      if (req.method === "POST") {
        await readJson(req);
        const chat = { id: randomUUID(), title: "New chat", updated_at: now(), messages: [] };
        chats.set(chat.id, chat);
        return json(res, 200, summary(chat));
      }
    }

    const chat = chats.get(parts[2]);
    if (!chat) return json(res, 404, { error: "chat not found" });

    if (parts.length === 3) {
      if (req.method === "GET") return json(res, 200, { ...summary(chat), messages: chat.messages });
      if (req.method === "PATCH") {
        const { title } = await readJson(req);
        if (typeof title !== "string" || !title.trim()) return json(res, 400, { error: "title is empty" });
        chat.title = title.trim();
        chat.updated_at = now();
        return json(res, 200, summary(chat));
      }
      if (req.method === "DELETE") {
        chats.delete(chat.id);
        res.writeHead(204);
        return res.end();
      }
    }
    if (parts.length === 4 && parts[3] === "messages" && req.method === "POST") {
      return await stream(req, res, chat);
    }
    json(res, 405, { error: "method not allowed" });
  } catch (err) {
    if (!res.headersSent) json(res, 500, { error: String(err) });
    else res.end();
  }
});

server.listen(PORT, "127.0.0.1", () => {
  console.log(`mock dancho api on http://127.0.0.1:${PORT}/api`);
});
