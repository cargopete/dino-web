// A stand-in for dancho-web-server that speaks RFC-0001 and RFC-0002's /api, in memory.
// Prompts containing "fail" end in an error event; "slow" doubles the delays.
// One session for the whole process: it starts signed in as an admin with no consent.
import http from "node:http";
import { randomUUID } from "node:crypto";

const PORT = Number(process.env.PORT ?? 8787);
const chats = new Map();
const users = new Map();
let session = null;

const now = () => new Date().toISOString();
const summary = (c) => ({ id: c.id, title: c.title, updated_at: c.updated_at });

function addUser(username, admin) {
  const u = { id: randomUUID(), username, admin, created_at: now(), last_seen_at: now(), consent: null, consent_at: null };
  users.set(u.id, u);
  return u;
}

const me = (u) => ({
  id: u.id,
  name: u.username,
  username: u.username,
  usage: { used: [...chats.values()].filter((c) => c.user_id === u.id).flatMap((c) => c.messages).filter((m) => m.role === "user").length, limit: 50 },
  consent: u.consent,
  admin: u.admin,
});

// Messages go out without their trace except on the admin routes.
const bare = (m) => {
  const out = { ...m };
  delete out.trace;
  return out;
};
const adminChat = (c) => ({ id: c.id, title: c.title, user: { id: c.user_id, username: users.get(c.user_id)?.username }, messages: c.messages });

function seed() {
  const mira = addUser("mira", false);
  mira.consent = "accepted";
  mira.consent_at = now();
  const chat = { id: randomUUID(), user_id: mira.id, title: "Sofia weather", created_at: now(), updated_at: now(), messages: [] };
  chat.messages.push(
    { id: randomUUID(), role: "user", content: "Weather in Sofia tomorrow?", sources: [], created_at: now(), feedback: null, trace: null },
    {
      id: randomUUID(),
      role: "assistant",
      content: "Mostly cloudy, 9 to 14 °C, light rain after 16:00 [1](https://www.sinoptik.bg/).",
      sources: [{ title: "Sinoptik", url: "https://www.sinoptik.bg/", snippet: "Прогноза за времето" }],
      created_at: now(),
      feedback: { rating: -1, comment: "It said 14, it was 8." },
      trace: trace({ query: "Sofia weather tomorrow" }, "finished"),
    },
    { id: randomUUID(), role: "user", content: "And Plovdiv?", sources: [], created_at: now(), feedback: null, trace: trace({ query: "Plovdiv weather" }, "failed") },
  );
  chats.set(chat.id, chat);
  session = addUser("pete", true).id;
}

function trace(input, ending) {
  return {
    model: "qwen3.7-plus",
    started_at: now(),
    duration_ms: 4180,
    ending,
    error: ending === "failed" ? "upstream model returned 529: overloaded" : null,
    usage: { input_tokens: 3120, output_tokens: 412, reasoning_tokens: 188 },
    reasoning: "The user wants a forecast. Search first, then answer briefly.\n\nPrefer a local source.",
    tools: [
      {
        id: randomUUID(),
        name: "web_search",
        input,
        ok: true,
        summary: "3 results",
        output: Array.from({ length: 40 }, (_, i) => `[${i + 1}] Result ${i + 1}\nhttps://example.com/${i + 1}\nA snippet of text that goes on for a while so the block wraps.`).join("\n\n"),
        duration_ms: 812,
      },
      { id: randomUUID(), name: "web_fetch", input: { url: "http://10.0.0.7/admin" }, ok: false, summary: "refused: private address", output: "refused: host resolves to a private address", duration_ms: 3 },
    ],
  };
}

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

  const user = { id: randomUUID(), role: "user", content, sources: [], created_at: now(), feedback: null, trace: null };
  chat.messages.push(user);
  send("user", bare(user));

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
      user.trace = trace({ query: content.slice(0, 80) }, "failed");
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
  const reply = {
    id: randomUUID(),
    role: "assistant",
    content: text,
    sources: SOURCES,
    created_at: now(),
    feedback: null,
    trace: trace({ query: content.slice(0, 80) }, "finished"),
  };
  chat.messages.push(reply);
  chat.updated_at = now();
  send("done", bare(reply));
  res.end();
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://localhost");
  const parts = url.pathname.split("/").filter(Boolean);
  try {
    if (parts[0] !== "api") return json(res, 404, { error: "not found" });
    if (parts[1] === "health") return json(res, 200, { ok: true });
    const path = parts.slice(1).join("/");

    if (parts[1] === "auth") {
      if (parts[2] === "logout") {
        session = null;
        return json(res, 204);
      }
      const { username } = await readJson(req);
      const name = String(username ?? "").trim() || "pete";
      const u = [...users.values()].find((x) => x.username === name) ?? addUser(name, true);
      session = u.id;
      return json(res, 200, me(u));
    }

    const u = session && users.get(session);
    if (!u) return json(res, 401, { error: "not signed in", code: "unauthorized" });
    u.last_seen_at = now();

    if (path === "me" && req.method === "GET") return json(res, 200, me(u));
    if (path === "me" && req.method === "DELETE") {
      for (const c of [...chats.values()]) if (c.user_id === u.id) chats.delete(c.id);
      users.delete(u.id);
      session = null;
      return json(res, 204);
    }
    if (path === "consent" && req.method === "POST") {
      const { accept } = await readJson(req);
      u.consent = accept ? "accepted" : "declined";
      u.consent_at = now();
      return json(res, 200, me(u));
    }
    if (parts[1] === "messages" && parts[3] === "feedback" && req.method === "POST") {
      const m = [...chats.values()].filter((c) => c.user_id === u.id).flatMap((c) => c.messages).find((x) => x.id === parts[2]);
      if (!m || m.role !== "assistant") return json(res, 404, { error: "message not found" });
      const { rating, comment } = await readJson(req);
      if (rating !== 1 && rating !== -1) return json(res, 400, { error: "rating must be 1 or -1" });
      m.feedback = { rating, comment: comment ?? null };
      return json(res, 200, m.feedback);
    }

    if (parts[1] === "admin") {
      if (!u.admin) return json(res, 403, { error: "forbidden", code: "forbidden" });
      const all = [...chats.values()];
      if (path === "admin/users") {
        const rows = [...users.values()].map((x) => {
          const mine = all.filter((c) => c.user_id === x.id);
          const msgs = mine.flatMap((c) => c.messages);
          const rated = (r) => msgs.filter((m) => m.feedback?.rating === r).length;
          const rest = { ...x };
          delete rest.admin;
          return { ...rest, chats: mine.length, messages: msgs.length, thumbs_up: rated(1), thumbs_down: rated(-1) };
        });
        return json(res, 200, rows.sort((a, b) => b.last_seen_at.localeCompare(a.last_seen_at)));
      }
      if (parts[2] === "users" && parts[4] === "chats") {
        const mine = all.filter((c) => c.user_id === parts[3]);
        return json(res, 200, mine.map((c) => ({ id: c.id, title: c.title, created_at: c.created_at, updated_at: c.updated_at, messages: c.messages.length })));
      }
      if (parts[2] === "chats") {
        const c = chats.get(parts[3]);
        return c ? json(res, 200, adminChat(c)) : json(res, 404, { error: "chat not found" });
      }
      if (path === "admin/export") {
        res.writeHead(200, { "content-type": "application/x-ndjson", "content-disposition": 'attachment; filename="dancho-export.jsonl"' });
        return res.end(all.map((c) => JSON.stringify(adminChat(c)) + "\n").join(""));
      }
      return json(res, 404, { error: "not found" });
    }

    if (parts[1] !== "chats") return json(res, 404, { error: "not found" });

    if (parts.length === 2) {
      if (req.method === "GET") {
        const list = [...chats.values()].filter((c) => c.user_id === u.id).sort((a, b) => b.updated_at.localeCompare(a.updated_at));
        return json(res, 200, list.map(summary));
      }
      if (req.method === "POST") {
        await readJson(req);
        const chat = { id: randomUUID(), user_id: u.id, title: "New chat", created_at: now(), updated_at: now(), messages: [] };
        chats.set(chat.id, chat);
        return json(res, 200, summary(chat));
      }
    }

    const chat = chats.get(parts[2]);
    if (!chat || chat.user_id !== u.id) return json(res, 404, { error: "chat not found" });

    if (parts.length === 3) {
      if (req.method === "GET") return json(res, 200, { ...summary(chat), messages: chat.messages.map(bare) });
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
      if (u.consent !== "accepted") return json(res, 403, { error: "consent required", code: "consent_required" });
      return await stream(req, res, chat);
    }
    json(res, 405, { error: "method not allowed" });
  } catch (err) {
    if (!res.headersSent) json(res, 500, { error: String(err) });
    else res.end();
  }
});

seed();
server.listen(PORT, "127.0.0.1", () => {
  console.log(`mock dancho api on http://127.0.0.1:${PORT}/api`);
});
