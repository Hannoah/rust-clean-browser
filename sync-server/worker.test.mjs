import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import worker from "./worker.mjs";

test("isolates accounts, rejects stale writes, and revokes sessions", async () => {
  const sql = new DatabaseSync(":memory:");
  sql.exec(readFileSync(new URL("./schema.sql", import.meta.url), "utf8"));
  const DB = {
    prepare(query) {
      const statement = sql.prepare(query);
      return { bind: (...args) => ({
        first: async () => statement.get(...args),
        run: async () => ({ meta: statement.run(...args) }),
      }) };
    },
  };
  const tokens = ["a".repeat(64), "b".repeat(64), "c".repeat(64)];
  for (const [i, token] of tokens.entries()) {
    const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(token));
    sql.prepare("INSERT INTO sessions VALUES (?, ?, ?)")
      .run(Buffer.from(hash).toString("hex"), String(i % 2), Math.floor(Date.now() / 1000) + 60);
  }
  function api(token, method = "GET", content, path = "/v1/bookmarks") {
    return worker.fetch(new Request(`https://sync.example${path}`, {
      method, headers: { Authorization: `Bearer ${token}` },
      body: content === undefined ? undefined : JSON.stringify(content),
    }), { DB });
  }
  const [alice, bob, aliceOtherDevice] = tokens;
  const initial = { source_label: "", bar: [], other: [], custom: [{ title: "Home", url: "https://example.com" }] };
  const empty = { ...initial, custom: [] };
  assert.equal((await api("invalid")).status, 401);
  assert.equal((await api(alice, "PUT", { revision: 0, document: initial })).status, 200);
  assert.deepEqual(await (await api(aliceOtherDevice)).json(), { revision: 1, document: initial });
  assert.deepEqual(await (await api(bob)).json(), { revision: 0, document: null });
  assert.equal((await api(alice, "PUT", { revision: 1, document: empty })).status, 200);
  assert.equal((await api(alice, "PUT", { revision: 1, document: initial })).status, 409);
  assert.equal((await api(alice, "PUT", { revision: 2, document: { ...empty, custom: [{ title: "Bad", url: "javascript:alert(1)" }] } })).status, 400);
  assert.deepEqual(await (await api(alice)).json(), { revision: 2, document: empty });
  assert.equal((await api(alice, "DELETE", undefined, "/v1/session")).status, 200);
  assert.equal((await api(alice)).status, 401);
});
