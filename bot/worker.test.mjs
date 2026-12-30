import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import worker from "./worker.mjs";

function fixture(t) {
  const db = new DatabaseSync(":memory:");
  db.exec(readFileSync(new URL("./schema.sql", import.meta.url), "utf8"));
  const DB = {
    prepare(sql) {
      return {
        bind(...args) {
          this.args = args;
          return this;
        },
        all() {
          return { results: db.prepare(sql).all(...(this.args || [])) };
        },
        run() {
          return { meta: db.prepare(sql).run(...this.args) };
        },
        first() {
          return this.all().results[0] || null;
        },
      };
    },
    batch(stmts) {
      db.exec("BEGIN");
      try {
        const out = stmts.map((s) => s.all());
        db.exec("COMMIT");
        return out;
      } catch (e) {
        db.exec("ROLLBACK");
        throw e;
      }
    },
  };
  const env = {
    DB,
    API_SECRET: "test-hook",
    WEBHOOK_ADMIN_SECRET: "test-secret",
    TELEGRAM_BOT_TOKEN: "test",
  };
  const calls = [];
  const orig = globalThis.fetch;
  const state = { failure: 0, upstream: 0 };
  globalThis.fetch = async (url, opts) => {
    if (!url.startsWith("https://api.telegram.org/")) {
      state.upstream++;
      if (
        url ===
          "https://github.com/AU-Mark/Intel-Chipset-URL/releases/latest" &&
        state.tag
      )
        return new Response(null, {
          status: 302,
          headers: {
            Location:
              "https://github.com/AU-Mark/Intel-Chipset-URL/releases/tag/" +
              state.tag,
          },
        });
      if (url.startsWith("https://raw.githubusercontent.com/") && state.catalog)
        return Response.json(state.catalog);
      if (url.includes("intel.") && state.intel) return state.intel(url);
      return Response.json({ IDS: [{ downloadInfo: { Version: "555.00" } }] });
    }
    const body = JSON.parse(opts.body);
    calls.push(body);
    if (state.failure)
      return Response.json({
        ok: false,
        error_code: state.failure,
        parameters: { retry_after: 7 },
      });
    if (body.secret_token) state.secret = body.secret_token;
    return Response.json({
      ok: true,
      result: {
        username: "LuceCoreAlarmBot",
        url: "https://luce-core.a-galimov901.workers.dev/telegram-webhook",
      },
    });
  };
  t.after(() => {
    db.close();
    globalThis.fetch = orig;
  });
  const req = (route, body, headers = {}) =>
    worker.fetch(
      new Request("https://example.org/" + route, {
        method: body ? "POST" : "GET",
        headers,
        body: body ? JSON.stringify(body) : undefined,
      }),
      env,
    );
  const chat = { id: 24, type: "private" };
  const webhook = (data) =>
    req("telegram-webhook", data, {
      "X-Telegram-Bot-Api-Secret-Token": state.secret,
    });
  const message = (text) =>
    webhook({ message: { text, chat, from: { id: 24 } } });
  const cb = (data) =>
    webhook({
      callback_query: {
        id: "1",
        message: { chat, message_id: 7 },
        from: { id: 24 },
        data,
      },
    });
  const setup = async () => {
    assert.equal(
      (await req("setup-webhook", {}, { Authorization: "Bearer test-secret" }))
        .status,
      200,
    );
  };
  const start = async () =>
    (await req("pair/start", { device: "Home <PC>" })).json();
  async function link() {
    const { code, bot_url } = await start();
    const publicCode = new URL(bot_url).searchParams.get("start");
    assert.notEqual(code, publicCode);
    assert.equal((await message("/start " + publicCode)).status, 200);
    return { code, publicCode };
  }
  const add = () =>
    db.exec("INSERT INTO devices VALUES('demo','PC','24',1,0,1,60)");
  return {
    req,
    db,
    env,
    calls,
    cb,
    start,
    link,
    setup,
    message,
    state,
    add,
    webhook,
  };
}
test("only authenticated private updates, setup via POST only", async (t) => {
  const { req, setup, webhook, calls } = fixture(t);
  assert.equal((await req("setup-webhook?secret=test-secret")).status, 404);
  assert.equal((await req("setup-webhook", {})).status, 401);
  assert.equal((await req("telegram-webhook", {})).status, 401);
  await setup();
  await webhook({
    message: {
      from: { id: 1 },
      chat: { id: -1, type: "group" },
      text: "/devices",
    },
  });
  assert.equal(calls.length, 3);
  assert.equal(calls[1].drop_pending_updates, false);
});
test("one claim, one pickup, independent PC secret, no duplicate device", async (t) => {
  const { db, setup, req, link, message, calls } = fixture(t);
  await setup();
  const { code, publicCode } = await link();
  assert.match(calls.at(-1).text, /&lt;PC&gt;/);
  await message("/start " + publicCode);
  assert.equal(db.prepare("SELECT count(*) n FROM devices").get().n, 1);
  const poll = async (k) => (await req("pair/status?code=" + k)).json();
  assert.equal((await poll(publicCode)).linked, false);
  const results = await Promise.all([poll(code), poll(code)]);
  assert.equal(results.filter((r) => r.linked && r.device_token).length, 1);
  assert.equal((await poll("rename_24")).linked, false);
});
test("three devices per chat and expiry", async (t) => {
  const { db, setup, link, req } = fixture(t);
  await setup();
  const { code } = await link();
  db.exec("UPDATE pairings SET created_at=1");
  assert.equal(
    (await (await req("pair/status?code=" + code)).json()).linked,
    false,
  );
  await Promise.all([link(), link(), link()]);
  assert.equal(db.prepare("SELECT count(*) n FROM devices").get().n, 3);
});
test("rename, HTML escaping, confirm unlink, no token in callback", async (t) => {
  const { db, setup, link, message, cb, calls } = fixture(t);
  await setup();
  await link();
  const token = db
    .prepare("SELECT device_token FROM devices")
    .get().device_token;
  await message("/devices");
  const [rename, unlink] = calls.at(-1).reply_markup.inline_keyboard[0];
  assert.ok(!rename.callback_data.includes(token.slice(0, 16)));
  await cb(rename.callback_data);
  await message("<office>");
  assert.match(calls.at(-1).text, /&lt;office&gt;/);
  await cb(unlink.callback_data);
  assert.equal(db.prepare("SELECT name FROM devices").get().name, "<office>");
  await cb(calls.at(-1).reply_markup.inline_keyboard[0][0].callback_data);
  assert.equal(db.prepare("SELECT count(*) n FROM devices").get().n, 0);
});
test("notify checks Telegram response, handles throttling and disables previews", async (t) => {
  const { req, state, calls, add } = fixture(t);
  add();
  const headers = { "X-Device-Token": "demo" };
  const notify = () => req("notify", { message: "test" }, headers);
  assert.equal((await req("notify", {})).status, 401);
  assert.equal((await req("notify", {}, headers)).status, 400);
  assert.equal((await notify()).status, 200);
  assert.equal(calls.at(-1).link_preview_options.is_disabled, true);
  state.failure = 429;
  assert.equal((await notify()).headers.get("Retry-After"), "7");
  state.failure = 500;
  assert.equal((await notify()).status, 502);
});
test("offline failure retries, duplicate cron is safe, shutdown suppresses alerts", async (t) => {
  const { env, req, db, add, state, calls } = fixture(t);
  add();
  const tick = () => worker.scheduled({}, env);
  state.failure = 500;
  await tick();
  assert.ok(db.prepare("SELECT notified FROM devices").get().notified < 0);
  db.exec("UPDATE devices SET notified=notified+600");
  state.failure = 0;
  await Promise.all([tick(), tick()]);
  assert.equal(calls.length, 2);
  const headers = { "X-Device-Token": "demo" };
  await req("heartbeat", { offline_alerts: true }, headers);
  await req("shutdown", {}, headers);
  db.exec("UPDATE devices SET last_seen=1");
  await tick();
  assert.equal(calls.length, 2);
});
test("warm driver cache avoids upstream requests", async (t) => {
  const { db, req, state } = fixture(t);
  db.exec("INSERT INTO driver_cache VALUES('nvidia_gpu','555.00',12,0,1)");
  db.exec(
    "INSERT INTO driver_cache VALUES('intel_chipset','10.1.20658.8883',12,0,1)",
  );
  const cached = await (await req("drivers")).json();
  assert.equal(cached.nvidia_gpu.release_ts, 12);
  assert.equal(state.upstream, 0);
});

test("per-PC interval, menu status, quiet mode and legacy clients", async (t) => {
  const { db, add, req, env, setup, message, calls } = fixture(t);
  add();
  await setup();
  const headers = { "X-Device-Token": "demo" };
  const beat = (minutes, enabled = true) =>
    req(
      "heartbeat",
      { offline_alerts: enabled, heartbeat_interval_minutes: minutes },
      headers,
    );
  for (const n of [0, 1441, 1.5, null, "60"])
    assert.equal((await beat(n)).status, 400);
  const age = (seconds) =>
    db.prepare("UPDATE devices SET last_seen=unixepoch()-?").run(seconds);
  const tick = () => worker.scheduled({}, env);
  for (const n of [1, 120, 1440, undefined]) {
    assert.equal((await beat(n)).status, 200);
    const interval = n ?? 60;
    age(interval * 60 + 590);
    await tick();
    await message("/devices");
    assert.ok(calls.at(-1).text.includes("🟢"));
    assert.ok(calls.at(-1).text.includes(interval + " мин"));
    age(interval * 60 + 601);
    await tick();
    assert.match(calls.at(-1).text, /Нет связи/);
    await message("/devices");
    assert.ok(calls.at(-1).text.includes("⚪"));
  }
  await beat(1, false);
  age(9999);
  const before = calls.length;
  await tick();
  assert.equal(calls.length, before);
});

test("Intel official fallback, no unrelated version or cache downgrade", async (t) => {
  const { env, db, state } = fixture(t);
  const tick = async (id) =>
    (await import("./worker.mjs?test=" + id)).default.scheduled({}, env);
  state.intel = (url) =>
    url.includes("intel.de")
      ? new Response("Release_notes_10.1.20658.8883-Public-Client.pdf")
      : new Response("Other product 10.1.99999.9000");
  await tick(1);
  const read = () =>
    db.prepare("SELECT * FROM driver_cache WHERE key='intel_chipset'").get();
  assert.equal(read().version, "10.1.20658.8883");
  db.exec("UPDATE driver_cache SET updated_at=1,release_ts=123");
  state.intel = () => new Response("utility version <b>10.1.20658.8883</b>");
  await tick(2);
  assert.equal(read().release_ts, 123);
  db.exec("UPDATE driver_cache SET updated_at=1");
  state.intel = () => new Response("utility version 10.1.9999.1000");
  await tick(3);
  assert.equal(read().version, "10.1.20658.8883");
  state.intel = () => new Response("Unavailable", { status: 503 });
  await tick(4);
  assert.equal(read().version, "10.1.20658.8883");
});

test("Intel catalog hint requires matching release notes hosted by Intel", async (t) => {
  const { env, db, state } = fixture(t);
  state.catalog = {
    Product: "Intel Chipset Device Software",
    Latest: { DownloadId: "925343", Version: "10.1.20658.8883" },
  };
  const tick = async (id) =>
    (await import("./worker.mjs?notes=" + id)).default.scheduled({}, env);
  const read = () =>
    db
      .prepare("SELECT version FROM driver_cache WHERE key='intel_chipset'")
      .get();
  state.intel = () => new Response("access denied");
  await tick(1);
  assert.equal(read(), undefined);
  state.intel = (url) =>
    url ===
    "https://downloadmirror.intel.com/925343/Release_notes_10.1.20658.8883-Public-Client.pdf"
      ? new Response("%PDF-1.6", {
          headers: { "Content-Type": "application/pdf" },
        })
      : new Response("unavailable");
  await tick(2);
  assert.equal(read().version, "10.1.20658.8883");
});

test("Intel cold cache requires consistent metadata when official sites fail", async (t) => {
  const { env, db, state } = fixture(t);
  db.exec("INSERT INTO driver_cache VALUES('amd_gpu','26.1.1',10,0,1)");
  state.intel = () => new Response("down", { status: 503 });
  state.catalog = {
    Product: "Intel Chipset Device Software",
    Latest: {
      DownloadId: "925343",
      Version: "10.1.20658.8883",
      IntelUrl: "https://downloadmirror.intel.com/925343/SetupChipset.exe",
      Url: "https://github.com/AU-Mark/Intel-Chipset-URL/releases/download/v10.1.20658.8883/SetupChipset.exe",
      FileSize: 1000,
      SHA256: "a".repeat(64),
    },
  };
  state.tag = "v10.1.9999.8888";
  const fetchDrivers = async (id) =>
    (
      await (
        await import("./worker.mjs?cold=" + id)
      ).default.fetch(new Request("https://example.org/drivers"), env)
    ).json();
  assert.equal((await fetchDrivers(1)).intel_chipset, null);
  state.tag = "v10.1.20658.8883";
  assert.equal(
    (await fetchDrivers(2)).intel_chipset.version,
    "10.1.20658.8883",
  );
});

test("D1 migration retains existing devices", () => {
  const db = new DatabaseSync(":memory:");
  db.exec(
    "CREATE TABLE devices(device_token TEXT PRIMARY KEY);INSERT INTO devices VALUES ('pc')",
  );
  db.exec(
    readFileSync(
      new URL("./migrations/001_heartbeat.sql", import.meta.url),
      "utf8",
    ),
  );
  assert.equal(
    db
      .prepare("SELECT heartbeat_minutes FROM devices WHERE device_token='pc'")
      .get().heartbeat_minutes,
    60,
  );
  db.close();
});

test("Sharing requires consent at both ends and isolates chats", async (t) => {
  const { db, env, setup, req, cb, calls } = fixture(t);
  await setup();
  db.exec(
    "INSERT INTO devices VALUES ('first','A','24',1,0,0,60),('second','B','24',1,0,0,60),('foreign','C','25',1,0,0,60)",
  );
  const api = (token, op, data = {}) =>
    req("devices/" + op, data, { "X-Device-Token": token });
  const list = async () => (await api("first", "list")).json();
  assert.equal((await api("invalid", "list")).status, 401);
  assert.equal((await api("first", "snapshot", { uptime: 32 })).status, 401);
  for (const token of ["first", "foreign", "second"]) {
    assert.equal((await api(token, "enable")).status, 200);
    const btn = calls.at(-1).reply_markup.inline_keyboard[0][0];
    await cb(btn.callback_data);
    if (token === "foreign") {
      assert.equal((await (await api(token, "list")).json()).approved, false);
      db.exec("UPDATE sharing SET approved=1 WHERE device_token='foreign'");
    }
    assert.equal((await list()).items.length, token === "second" ? 2 : 1);
  }
  const data = {
    uptime: 123,
    secret: "secret",
    backup: "C:/secret",
    volumes: [{ drive: "E:", total: 333, free: 23 }],
  };
  await api("second", "snapshot", data);
  const items = (await list()).items;
  assert.equal(items.find((i) => !i.local).summary.uptime, 123);
  assert.doesNotMatch(JSON.stringify(items), /first|second|foreign|secret/);
  let sent = 0;
  env.HUB = {
    idFromName: (x) => x,
    get: () => ({
      fetch: () => {
        sent++;
        return Response.json(true);
      },
    }),
  };
  const id = items.find((i) => !i.local).id;
  for (let i = 0; i < 2; i++) await api("first", "refresh", { id });
  assert.equal(sent, 1);
  await api("second", "disable");
  assert.equal((await list()).items.length, 1);
  await api("first", "refresh", { id });
  assert.equal(sent, 1);
  await req("unlink", {}, { "X-Device-Token": "first" });
  assert.equal(
    db
      .prepare("SELECT count(*) AS c FROM sharing WHERE device_token='first'")
      .get().c,
    0,
  );
});
