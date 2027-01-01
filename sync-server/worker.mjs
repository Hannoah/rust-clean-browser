const MAX_BYTES = 1_000_000;
const alphabet = /^[a-zA-Z0-9_-]+$/;
const json = (body, status = 200) => Response.json(body, {
  status, headers: { "Cache-Control": "no-store" },
});

async function digest(token) {
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token));
  return Array.from(new Uint8Array(hash), b => b.toString(16).padStart(2, "0")).join("");
}

async function body(request) {
  const reader = request.body?.getReader();
  if (!reader) throw new Error("Missing body");
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let size = 0;
  let raw = "";
  while (true) {
    const { done, value } = await reader.read();
    if (done) return JSON.parse(raw + decoder.decode());
    size += value.length;
    if (size > MAX_BYTES) {
      await reader.cancel();
      throw new Error("Body too large");
    }
    raw += decoder.decode(value, { stream: true });
  }
}

function validDocument(doc) {
  const text = value => typeof value === "string" && value.length <= 8192;
  const url = value => {
    if (!text(value)) return false;
    try { return ["https:", "http:"].includes(new URL(value).protocol); }
    catch { return false; }
  };
  const item = node => text(node?.title) && url(node.url);
  const list = (nodes, depth) => depth <= 32 && Array.isArray(nodes) && nodes.every(node =>
    node?.kind === "url" ? item(node) :
      node?.kind === "folder" && text(node.title) && list(node.children, depth + 1));
  return text(doc?.source_label) && list(doc.bar, 0) && list(doc.other, 0)
    && Array.isArray(doc.custom) && doc.custom.every(item);
}

async function login(env, input) {
  const { code, verifier, redirect_uri } = input;
  if (typeof code !== "string" || code.length > 2048 ||
      typeof verifier !== "string" || verifier.length !== 64 || !alphabet.test(verifier) ||
      typeof redirect_uri !== "string" || !/^http:\/\/127\.0\.0\.1:[1-9][0-9]{0,4}\/callback$/.test(redirect_uri)) {
    return json({ error: "Invalid authorization request" }, 400);
  }
  const grant = await fetch("https://oauth2.googleapis.com/token", {
    method: "POST",
    body: new URLSearchParams({
      code, code_verifier: verifier, redirect_uri, grant_type: "authorization_code",
      client_id: env.GOOGLE_CLIENT_ID, client_secret: env.GOOGLE_CLIENT_SECRET,
    }),
  });
  if (!grant.ok) return json({ error: "Google sign-in failed" }, 401);
  const { access_token } = await grant.json();
  const profile = await fetch("https://openidconnect.googleapis.com/v1/userinfo", {
    headers: { Authorization: `Bearer ${access_token}` },
  });
  if (!profile.ok) return json({ error: "Google identity unavailable" }, 401);
  const { sub } = await profile.json();
  if (typeof sub !== "string" || !sub) return json({ error: "Google identity unavailable" }, 401);
  const token = Array.from(crypto.getRandomValues(new Uint8Array(32)), b => b.toString(16).padStart(2, "0")).join("");
  const now = Math.floor(Date.now() / 1000);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM sessions WHERE expires <= ?").bind(now),
    env.DB.prepare("INSERT INTO sessions VALUES (?, ?, ?)").bind(await digest(token), sub, now + 90 * 86400),
  ]);
  return json({ token, account: sub });
}

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    try {
      if (request.method === "GET" && path === "/v1/config") {
        if (!env.GOOGLE_CLIENT_ID || !env.GOOGLE_CLIENT_SECRET) return json({ error: "Sign-in unavailable" }, 503);
        return json({ client_id: env.GOOGLE_CLIENT_ID });
      }
      if (request.method === "POST" && path === "/v1/login") {
        if (!env.GOOGLE_CLIENT_ID || !env.GOOGLE_CLIENT_SECRET) return json({ error: "Sign-in unavailable" }, 503);
        return await login(env, await body(request));
      }
      if (path !== "/v1/bookmarks" && path !== "/v1/session") return json({}, 404);
      const token = request.headers.get("Authorization")?.match(/^Bearer ([0-9a-f]{64})$/)?.[1];
      if (!token) return json({}, 401);
      const key = await digest(token);
      const session = await env.DB.prepare("SELECT account FROM sessions WHERE digest = ? AND expires > ?")
        .bind(key, Math.floor(Date.now() / 1000)).first();
      if (!session) return json({}, 401);
      if (request.method === "DELETE" && path === "/v1/session") {
        await env.DB.prepare("DELETE FROM sessions WHERE digest = ?").bind(key).run();
        return json({});
      }
      if (path !== "/v1/bookmarks") return json({}, 405);
      if (request.method === "GET") {
        const row = await env.DB.prepare("SELECT revision, document FROM bookmarks WHERE account = ?")
          .bind(session.account).first();
        return json(row ? { revision: row.revision, document: JSON.parse(row.document) } : { revision: 0, document: null });
      }
      if (request.method !== "PUT") return json({}, 405);
      const { revision, document } = await body(request);
      if (!Number.isSafeInteger(revision) || revision < 0 || !validDocument(document)) {
        return json({ error: "Invalid bookmark data" }, 400);
      }
      const raw = JSON.stringify(document);
      const result = revision === 0
        ? await env.DB.prepare("INSERT INTO bookmarks VALUES (?, 1, ?) ON CONFLICT DO NOTHING")
          .bind(session.account, raw).run()
        : await env.DB.prepare("UPDATE bookmarks SET revision = revision + 1, document = ? WHERE account = ? AND revision = ?")
          .bind(raw, session.account, revision).run();
      return result.meta.changes === 1 ? json({ revision: revision + 1, document }) : json({}, 409);
    } catch (error) {
      if (error instanceof SyntaxError || error.message === "Body too large" || error.message === "Missing body") {
        return json({ error: "Invalid request body" }, 400);
      }
      return json({ error: "Sync service unavailable" }, 503);
    }
  },
};
