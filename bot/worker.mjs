const MAX_DEVICES_PER_CHAT = 3;
const RELEASES_URL = "https://github.com/zetrale/luce-core/releases/latest";
const BOT = "LuceCoreAlarmBot";
const WEBHOOK = "https://luce-core.a-galimov901.workers.dev/telegram-webhook";
const TTL = 600;
const PAIR_TTL = 180; // Windows polls 90 times, two seconds apart.
const GRACE_SECONDS = 10 * 60;
const ok = () => new Response("OK");
const unauthorized = () => new Response("Unauthorized", { status: 401 });
const json = (data) =>
  Response.json(data, { headers: { "Cache-Control": "no-store" } });
const clean = (text, limit) =>
  Array.from(text.replace(/[\u0000-\u001f]+/g, " ").trim())
    .slice(0, limit)
    .join("");

async function digest(value) {
  const bytes = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(value),
  );
  return Array.from(new Uint8Array(bytes), (b) =>
    b.toString(16).padStart(2, "0"),
  ).join("");
}

async function webhookSecret(env) {
  if (!env.API_SECRET) throw new Error("Missing secret");
  return digest("luce-core/webhook/v1/" + env.API_SECRET);
}

async function readBody(request) {
  if (!request.body || Number(request.headers.get("Content-Length")) > 65536)
    return null;
  const reader = request.body.getReader();
  const decoder = new TextDecoder();
  let size = 0,
    text = "";
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if ((size += value.length) > 65536) {
      await reader.cancel();
      return null;
    }
    text += decoder.decode(value, { stream: true });
  }
  try {
    return JSON.parse(text + decoder.decode());
  } catch {
    return null;
  }
}

class TelegramError extends Error {
  constructor(code, retry, method, description) {
    super("Telegram request failed");
    this.code = code;
    this.retry = retry;
    this.method = method;
    this.description = description;
  }
}

async function telegram(env, method, payload = {}) {
  const res = await fetch(
    "https://api.telegram.org/bot" + env.TELEGRAM_BOT_TOKEN + "/" + method,
    {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
      signal: AbortSignal.timeout(8000),
    },
  );
  const data = await res.json().catch(() => null);
  if (res.ok && data?.ok === true) return data.result;
  if (
    method === "editMessageText" &&
    data?.description?.includes("message is not modified")
  )
    return;
  throw new TelegramError(
    data?.error_code || res.status || 502,
    data?.parameters?.retry_after,
    method,
    data?.description,
  );
}

function sendTelegram(env, chat_id, text, reply_markup) {
  return telegram(env, "sendMessage", {
    chat_id,
    text,
    parse_mode: "HTML",
    reply_markup,
    link_preview_options: { is_disabled: true },
  });
}

function editTelegramMessage(env, chat_id, message_id, text, reply_markup) {
  return telegram(env, "editMessageText", {
    chat_id,
    message_id,
    text,
    parse_mode: "HTML",
    reply_markup,
    link_preview_options: { is_disabled: true },
  });
}

async function answerCallbackQuery(env, callback_query_id, text) {
  try {
    await telegram(env, "answerCallbackQuery", { callback_query_id, text });
  } catch {
    console.warn("Callback acknowledgement failed");
  }
}

export default {
  async fetch(request, env) {
    try {
      return await route(request, env);
    } catch (e) {
      const code = e instanceof TelegramError ? e.code : 0;
      console.warn("Worker request failed", code);
      if (code === 429)
        return new Response("Busy", {
          status: 429,
          headers: { "Retry-After": String(e.retry || 30) },
        });
      if (
        new URL(request.url).pathname === "/telegram-webhook" &&
        [400, 403].includes(code)
      )
        return ok();
      return new Response("Delivery unavailable", {
        status: code === 400 ? 422 : 502,
      });
    }
  },

  async scheduled(event, env) {
    const now = Math.floor(Date.now() / 1000);
    const tasks = await Promise.allSettled([
      env.DB.batch([
        // A PC that never collected its token must not occupy a slot indefinitely.
        env.DB.prepare(
          `DELETE FROM devices WHERE device_token IN
          (SELECT device_token FROM pairings WHERE length(code)=64 AND created_at<=? AND device_token IS NOT NULL)`,
        ).bind(now - PAIR_TTL),
        env.DB.prepare(
          "DELETE FROM pairings WHERE created_at<=? AND length(code)=64",
        ).bind(now - PAIR_TTL),
        env.DB.prepare("DELETE FROM pairings WHERE created_at<=?").bind(
          now - TTL,
        ),
      ]),
      getLatestDrivers(env, now, true),
      checkOffline(env, now),
    ]);
    if (tasks.some((t) => t.status === "rejected"))
      throw new Error("Scheduled task failed");
  },
};

async function route(request, env) {
  const url = new URL(request.url);
  const now = Math.floor(Date.now() / 1000);
  const post = request.method === "POST";
  const db = env.DB;

  if (url.pathname.startsWith("/devices/"))
    return devices(request, env, url.pathname.slice(9), now);
  if (url.pathname === "/setup-webhook" && post) {
    const key = request.headers
      .get("Authorization")
      ?.match(/^Bearer (\S+)$/)?.[1];
    if (!key || !env.WEBHOOK_ADMIN_SECRET || key !== env.WEBHOOK_ADMIN_SECRET)
      return unauthorized();
    try {
      const me = await telegram(env, "getMe");
      if (me.username.toLowerCase() !== BOT.toLowerCase())
        return new Response("Unexpected bot", { status: 409 });
      await telegram(env, "setWebhook", {
        url: WEBHOOK,
        secret_token: await webhookSecret(env),
        allowed_updates: ["message", "callback_query"],
        drop_pending_updates: false,
      });
      const info = await telegram(env, "getWebhookInfo");
      return json({
        bot: me.username,
        configured: info.url === WEBHOOK,
        pending: info.pending_update_count,
      });
    } catch (e) {
      if (!(e instanceof TelegramError)) throw e;
      return Response.json(
        {
          step: e.method,
          code: e.code,
          reason: String(e.description || "No response")
            .replace(/[a-zA-Z0-9_-]{20,}/g, "...")
            .slice(0, 150),
        },
        { status: 502 },
      );
    }
  }

  if (url.pathname === "/telegram-webhook" && post) {
    const header = request.headers.get("X-Telegram-Bot-Api-Secret-Token");
    if (!header || header !== (await webhookSecret(env))) return unauthorized();
    const update = await readBody(request);
    const msg = update?.callback_query?.message || update?.message;
    const from = update?.callback_query?.from || msg?.from;
    if (
      msg?.chat?.type !== "private" ||
      !from?.id ||
      from.id !== msg.chat.id ||
      from.is_bot
    )
      return ok();
    return handleUpdate(env, update, now);
  }

  if (url.pathname === "/pair/start" && post) {
    const body = await readBody(request);
    if (typeof body?.device !== "string")
      return new Response("Invalid device", { status: 400 });
    const device = clean(body.device, 64) || "Unknown-PC";
    // Only the PC knows the polling secret. Telegram receives its public digest.
    const code = crypto.randomUUID().replaceAll("-", "");
    const publicCode = await digest(code);
    await db
      .prepare("INSERT INTO pairings (code,device,created_at) VALUES (?,?,?)")
      .bind(publicCode, device, now)
      .run();
    return json({
      code,
      bot_url: "https://t.me/" + BOT + "?start=" + publicCode,
    });
  }
  if (url.pathname === "/pair/status" && request.method === "GET") {
    const key = url.searchParams.get("code") || "";
    if (!/^[a-f0-9]{32}$/.test(key)) return json({ linked: false });
    const code = await digest(key);
    const row = await db
      .prepare(
        `DELETE FROM pairings WHERE code=? AND created_at>?
      AND device_token IS NOT NULL AND EXISTS (SELECT 1 FROM devices d WHERE d.device_token=pairings.device_token)
      RETURNING chat_id,device_token`,
      )
      .bind(code, now - PAIR_TTL)
      .first();
    return json(row ? { linked: true, ...row } : { linked: false });
  }

  if (url.pathname === "/drivers" && request.method === "GET") {
    const drivers = await getLatestDrivers(env, now, false);
    return Response.json(drivers, {
      headers: { "Cache-Control": "public, max-age=300" },
    });
  }
  if (
    !post ||
    !["/notify", "/heartbeat", "/shutdown", "/unlink"].includes(url.pathname)
  )
    return new Response("Not Found", { status: 404 });
  const token = request.headers.get("X-Device-Token");
  if (!token || token.length > 128) return unauthorized();
  if (url.pathname === "/notify") {
    const row = await db
      .prepare("SELECT chat_id FROM devices WHERE device_token=?")
      .bind(token)
      .first();
    if (!row) return unauthorized();
    const body = await readBody(request);
    if (
      typeof body?.message !== "string" ||
      !body.message.trim() ||
      body.message.length > 4096
    )
      return new Response("Invalid message", { status: 400 });
    await sendTelegram(env, row.chat_id, body.message);
    return json({ ok: true });
  }
  let stmt;
  if (url.pathname === "/heartbeat") {
    const body = await readBody(request);
    const minutes =
      body?.heartbeat_interval_minutes === undefined
        ? 60
        : body.heartbeat_interval_minutes;
    if (
      typeof body?.offline_alerts !== "boolean" ||
      !Number.isInteger(minutes) ||
      minutes < 1 ||
      minutes > 1440
    )
      return new Response("Invalid heartbeat", { status: 400 });
    stmt = db
      .prepare(
        "UPDATE devices SET last_seen=?, notified=0, offline_alerts=?, heartbeat_minutes=? WHERE device_token=?",
      )
      .bind(now, Number(body.offline_alerts), minutes, token);
  } else if (url.pathname === "/shutdown") {
    stmt = db
      .prepare("UPDATE devices SET notified=1 WHERE device_token=?")
      .bind(token);
  } else {
    stmt = db.prepare("DELETE FROM devices WHERE device_token=?").bind(token);
  }
  return (await stmt.run()).meta.changes ? json({ ok: true }) : unauthorized();
}

async function handleUpdate(env, update, now) {
  const db = env.DB;
  const cb = update.callback_query;
  const msg = cb?.message || update.message;
  const chatId = String(msg.chat.id);
  const rename = "rename_" + chatId;
  const clearRename = () =>
    db
      .prepare("DELETE FROM pairings WHERE code=? AND chat_id=?")
      .bind(rename, chatId)
      .run();
  const send = (p) => sendTelegram(env, chatId, p.text, p.replyMarkup);
  const edit = (p) =>
    editTelegramMessage(env, chatId, msg.message_id, p.text, p.replyMarkup);
  const list = () => buildDevicesMessage(env, chatId, now);
  if (cb) {
    const data = cb.data;
    if (typeof data === "string" && /^(allow|stop):[a-f0-9-]{36}$/.test(data)) {
      const [action, nonce] = data.split(":");
      const allow = action === "allow";
      const sql = allow
        ? "UPDATE sharing SET approved=1 WHERE approved=0 AND started>=? AND nonce=?"
        : "DELETE FROM sharing WHERE nonce=?";
      const res = await db
        .prepare(
          sql +
            " AND device_token IN (SELECT device_token FROM devices WHERE chat_id=?)",
        )
        .bind(...(allow ? [now - 600] : []), nonce, chatId)
        .run();
      await answerCallbackQuery(
        env,
        cb.id,
        res.meta.changes
          ? allow
            ? "Доступ разрешён"
            : "Доступ закрыт"
          : "Запрос больше не действует",
      );
      if (res.meta.changes)
        await editTelegramMessage(
          env,
          chatId,
          msg.message_id,
          allow ? "Обмен сводками разрешён." : "Обмен сводками отключён.",
          allow
            ? {
                inline_keyboard: [
                  [{ text: "Отозвать доступ", callback_data: "stop:" + nonce }],
                ],
              }
            : undefined,
        );
      return ok();
    }
    const ack = (text) => answerCallbackQuery(env, cb.id, text);
    if (
      [
        "menu:main",
        "menu:devices",
        "devices:refresh",
        "rename_cancel",
      ].includes(data)
    ) {
      await Promise.all([ack(), clearRename()]);
      await edit(data === "menu:main" ? buildMainMenuMessage() : await list());
      return ok();
    }
    const match = /^(rename|unlink|confirm):([0-9a-f]{24})$/.exec(data);
    if (!match) {
      await ack("Обнови список через /devices");
      return ok();
    }
    const [, action, id] = match;
    const { results } = await db
      .prepare("SELECT device_token,name FROM devices WHERE chat_id=?")
      .bind(chatId)
      .all();
    const target = (
      await Promise.all(
        results.map(async (d) =>
          (await deviceId(d.device_token)) === id ? d : null,
        ),
      )
    ).find(Boolean);
    if (!target) {
      await ack("Устройство не найдено");
      return ok();
    }
    const name = escapeHtml(target.name);
    if (action === "rename") {
      await db
        .prepare(
          "INSERT OR REPLACE INTO pairings(code,device,created_at,chat_id,device_token) VALUES(?,?,?,?,?)",
        )
        .bind(rename, target.name, now, chatId, target.device_token)
        .run();
      await ack();
      await sendTelegram(
        env,
        chatId,
        "✏️ Новое имя для <b>" + name + "</b> · до 32 символов",
        {
          inline_keyboard: [
            [{ text: "Отмена", callback_data: "rename_cancel" }],
          ],
        },
      );
    } else if (action === "unlink") {
      await Promise.all([ack(), clearRename()]);
      await edit({
        text:
          "Отвязать <b>" +
          name +
          "</b>? Уведомления с этого ПК перестанут приходить.",
        replyMarkup: {
          inline_keyboard: [
            [
              { text: "Отвязать", callback_data: "confirm:" + id },
              { text: "Отмена", callback_data: "menu:devices" },
            ],
          ],
        },
      });
    } else {
      await db
        .prepare("DELETE FROM devices WHERE chat_id=? AND device_token=?")
        .bind(chatId, target.device_token)
        .run();
      await ack("Устройство отвязано");
      await edit(await list());
    }
    return ok();
  }
  if (typeof msg.text !== "string") return ok();
  const text = msg.text
    .trim()
    .replace(/^\/(start|menu|devices)@LuceCoreAlarmBot(?=\s|$)/i, "/$1");
  if (text.startsWith("/start ")) {
    const code = text.slice(7).trim();
    if (!/^[0-9a-f]{64}$/.test(code)) {
      await sendTelegram(
        env,
        chatId,
        "Ссылка устарела. Запроси новую в Luce Core.",
      );
      return ok();
    }
    const token = crypto.randomUUID();
    // D1 executes a batch transactionally. Only a newly claimed code can create a device.
    const [claim, , count] = await db.batch([
      db
        .prepare(
          `UPDATE pairings SET chat_id=?,device_token=? WHERE code=? AND chat_id IS NULL
        AND device_token IS NULL AND created_at>? AND (SELECT COUNT(*) FROM devices WHERE chat_id=?) < ?
        RETURNING device`,
        )
        .bind(
          chatId,
          token,
          code,
          now - PAIR_TTL,
          chatId,
          MAX_DEVICES_PER_CHAT,
        ),
      db
        .prepare(
          `INSERT INTO devices(device_token,name,chat_id,last_seen,notified,offline_alerts)
        SELECT device_token,device,chat_id,?,0,0 FROM pairings WHERE code=? AND device_token=?`,
        )
        .bind(now, code, token),
      db
        .prepare("SELECT COUNT(*) AS n FROM devices WHERE chat_id=?")
        .bind(chatId),
    ]);
    const n = count.results[0].n;
    if (!claim.results.length) {
      if (n >= MAX_DEVICES_PER_CHAT) {
        const p = await list();
        await sendTelegram(
          env,
          chatId,
          "Подключены все три ПК. Отвяжи один, чтобы добавить новый.\n\n" +
            p.text,
          p.replyMarkup,
        );
      } else
        await sendTelegram(
          env,
          chatId,
          "Ссылка устарела или уже использована. Проверь подключение в Luce Core.",
        );
      return ok();
    }
    await clearRename();
    await sendTelegram(
      env,
      chatId,
      `🟢 <b>ПК подключён</b>\n\n${escapeHtml(claim.results[0].device)} · ${n} из ${MAX_DEVICES_PER_CHAT}`,
      {
        inline_keyboard: [
          [
            { text: "Мои устройства", callback_data: "menu:devices" },
            {
              text: "Переименовать",
              callback_data: "rename:" + (await deviceId(token)),
            },
          ],
        ],
      },
    );
  } else if (["/start", "/menu", "/devices"].includes(text)) {
    await clearRename();
    await send(text === "/devices" ? await list() : buildMainMenuMessage());
  } else if (!text.startsWith("/") && text) {
    const name = clean(text, 32);
    if (!name) return ok();
    const pending = await db
      .prepare(
        "DELETE FROM pairings WHERE code=? AND chat_id=? AND created_at>? RETURNING device_token",
      )
      .bind(rename, chatId, now - TTL)
      .first();
    if (pending) {
      await db
        .prepare("UPDATE devices SET name=? WHERE device_token=? AND chat_id=?")
        .bind(name, pending.device_token, chatId)
        .run();
      await send(await list());
    }
  }
  return ok();
}

async function deviceId(token) {
  return (await digest("device:" + token)).slice(0, 24);
}

async function checkOffline(env, now) {
  // Claim one bounded batch. Abandoned claims expire after five minutes.
  const { results } = await env.DB.prepare(
    `UPDATE devices SET notified=? WHERE device_token IN (
    SELECT device_token FROM devices WHERE offline_alerts=1 AND last_seen<? AND last_seen+heartbeat_minutes*60<?
    AND (notified=0 OR (notified<0 AND notified>?))
    ORDER BY (notified=0) DESC, notified DESC, last_seen LIMIT 16) RETURNING device_token,chat_id,name,last_seen`,
  )
    .bind(-now, now - GRACE_SECONDS - 60, now - GRACE_SECONDS, 300 - now)
    .all();
  const chats = new Map();
  for (const row of results) {
    if (!chats.has(row.chat_id)) chats.set(row.chat_id, []);
    chats.get(row.chat_id).push(row);
  }
  const queue = [...chats.entries()];
  async function deliver() {
    while (queue.length) {
      const [chatId, rows] = queue.shift();
      const body = rows
        .map(
          (r) =>
            escapeHtml(r.name) + " · " + formatMskDate(r.last_seen) + " МСК",
        )
        .join("\n");
      let state = 2;
      try {
        await sendTelegram(
          env,
          chatId,
          "🟠 <b>Нет связи с ПК</b>\n\nПоследний сигнал\n" + body,
        );
      } catch (err) {
        console.warn("Offline delivery failed", err.code || 0);
        state = err.code === 403 ? 2 : -now;
      }
      await env.DB.batch(
        rows.map((r) =>
          env.DB.prepare(
            "UPDATE devices SET notified=? WHERE device_token=? AND last_seen=? AND notified=?",
          ).bind(state, r.device_token, r.last_seen, -now),
        ),
      );
    }
  }
  await Promise.all(Array.from({ length: Math.min(4, queue.length) }, deliver));
}

function buildMainMenuMessage() {
  return {
    text:
      `⚡️ <b>Luce Core</b> — мониторинг стабильности Windows\n\n` +
      `К одному аккаунту можно подключить до <b>${MAX_DEVICES_PER_CHAT} компьютеров</b>.\n` +
      `Выберите действие ниже:`,
    replyMarkup: {
      inline_keyboard: [
        [{ text: "🖥 Мои устройства", callback_data: "menu:devices" }],
        [{ text: "⬇️ Скачать Luce Core (Windows)", url: RELEASES_URL }],
      ],
    },
  };
}

async function buildDevicesMessage(env, chatId, now) {
  const { results } = await env.DB.prepare(
    `SELECT device_token, name, last_seen, notified, offline_alerts, heartbeat_minutes FROM devices WHERE chat_id = ? ORDER BY last_seen DESC`,
  )
    .bind(chatId)
    .all();

  const list = results || [];
  if (list.length === 0) {
    return {
      text:
        `🖥 <b>Ваши устройства (0 из ${MAX_DEVICES_PER_CHAT})</b>\n\n` +
        `Пока не привязано ни одного компьютера.\n` +
        `Скачайте <b>Luce Core</b>, запустите на ПК и нажмите «Подключить Telegram».`,
      replyMarkup: {
        inline_keyboard: [
          [{ text: "⬇️ Скачать Luce Core (Windows)", url: RELEASES_URL }],
          [{ text: "⬅️ В меню", callback_data: "menu:main" }],
        ],
      },
    };
  }

  const lines = [
    `🖥 <b>Ваши устройства (${list.length} из ${MAX_DEVICES_PER_CHAT}):</b>\n`,
  ];
  const buttons = [];

  for (let i = 0; i < list.length; i++) {
    const d = list[i];
    const isOnline =
      d.notified === 0 &&
      now - d.last_seen <= d.heartbeat_minutes * 60 + GRACE_SECONDS;
    const dot = isOnline ? "🟢" : "⚪";
    const mode = d.offline_alerts ? "24/7" : "тихий";
    const seenStr = formatMskDate(d.last_seen);

    lines.push(
      `${i + 1}. ${dot} <b>${escapeHtml(d.name)}</b> (${mode})\n` +
        `    Последний сигнал: <code>${seenStr} МСК</code> · каждые ${d.heartbeat_minutes} мин`,
    );

    const shortToken = await deviceId(d.device_token);
    buttons.push([
      {
        text: `✏️ ${d.name}`,
        callback_data: `rename:${shortToken}`,
      },
      {
        text: `Отвязать №${i + 1}`,
        callback_data: `unlink:${shortToken}`,
      },
    ]);
  }

  buttons.push([
    { text: "🔄 Обновить", callback_data: "devices:refresh" },
    { text: "⬇️ Скачать", url: RELEASES_URL },
  ]);
  buttons.push([{ text: "⬅️ В главное меню", callback_data: "menu:main" }]);

  return {
    text: lines.join("\n"),
    replyMarkup: { inline_keyboard: buttons },
  };
}

function formatMskDate(ts) {
  return new Date(ts * 1000).toLocaleString("ru-RU", {
    timeZone: "Europe/Moscow",
    hour: "2-digit",
    minute: "2-digit",
    day: "2-digit",
    month: "2-digit",
  });
}

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

// Match the product description or the release notes, never unrelated page versions.
function parseIntel(html) {
  const text = html
    .replace(/<[^>]*>|&nbsp;|&#160;/gi, " ")
    .replace(/\s+/g, " ");
  const version =
    text.match(/utility version\s+(10\.1\.\d{3,6}\.\d{1,6})\b/i)?.[1] ||
    html.match(
      /Release_notes_(10\.1\.\d{3,6}\.\d{1,6})-Public-Client\.pdf/i,
    )?.[1] ||
    html.match(
      /<meta[^>]+(?:name|itemprop)=["'](?:version|softwareVersion)["'][^>]+content=["'](10\.1\.\d{3,6}\.\d{1,6})["']/i,
    )?.[1];
  if (!version) return null;
  // Keep the first observation time unless Intel explicitly states a release date.
  const date = html.match(/"datePublished"\s*:\s*"(\d{4}-\d{2}-\d{2})/i)?.[1];
  const stamp = date && Date.parse(date);
  return {
    version,
    release_ts: stamp && stamp <= Date.now() ? Math.floor(stamp / 1000) : null,
    is_hotfix: false,
  };
}

async function fetchIntel(headers) {
  const page = async (domain, region) => {
    const url =
      "https://www.intel." +
      domain +
      "/content/www/" +
      region +
      "/download/19347/chipset-inf-utility.html";
    const item = parseIntel(await (await download(url, headers)).text());
    if (!item) throw new Error("Missing Intel Chipset INF version");
    return item;
  };
  try {
    return await page("com", "us/en");
  } catch {
    return Promise.any([
      intelReleaseNotes(headers).then((item) => {
        if (!item) throw new Error("No matching release notes");
        return item;
      }),
      page("de", "de/de"),
      page("fr", "fr/fr"),
      page("co.jp", "jp/ja"),
    ]);
  }
}

// Only metadata is used. Never fetch an installer or follow a URL from the index.
async function intelReleaseNotes(headers) {
  const index = await download(
    "https://raw.githubusercontent.com/AU-Mark/Intel-Chipset-URL/main/data/IntelChipset.json",
    headers,
  );
  const data = await index.json();
  const { DownloadId: id, Version: version } = data.Latest || {};
  if (
    data.Product !== "Intel Chipset Device Software" ||
    !/^[0-9]{5,9}$/.test(String(id)) ||
    typeof version !== "string" ||
    !/^10\.1\.\d{3,6}\.\d{1,6}$/.test(version)
  )
    return null;
  if (await hasIntelNotes(id, version).catch(() => false))
    return { version, release_ts: null, is_hotfix: false };
  // These two records are from the same publisher. Compare them for consistency,
  // not as a substitute for verifying software. The client links only to Intel.
  const entry = data.Latest;
  if (
    entry.IntelUrl !==
      "https://downloadmirror.intel.com/" + id + "/SetupChipset.exe" ||
    !/^[a-f0-9]{64}$/i.test(entry.SHA256) ||
    !Number.isSafeInteger(entry.FileSize) ||
    entry.FileSize <= 0
  )
    return null;
  const releases = "https://github.com/AU-Mark/Intel-Chipset-URL/releases/";
  if (entry.Url !== releases + "download/v" + version + "/SetupChipset.exe")
    return null;
  // Compare the public release tag without following redirects or calling the REST API.
  const latest = await fetch(releases + "latest", {
    method: "HEAD",
    redirect: "manual",
    signal: AbortSignal.timeout(4000),
  }).catch(() => null);
  const tagMatches =
    latest?.status === 302 &&
    latest.headers.get("location") === releases + "tag/v" + version;
  // Last independently checked Intel metadata, only accepted if the live catalog still agrees.
  const known =
    String(id) === "925343" &&
    version === "10.1.20658.8883" &&
    entry.SHA256.toUpperCase() ===
      "F20B9F97E9A81E613D4D529AAD5D3948F5E449998CD118C6DEF4037CA6536446";
  if (!tagMatches && !known) return null;
  return { version, release_ts: null, is_hotfix: false };
}

async function hasIntelNotes(id, version) {
  const notes = await fetch(
    "https://downloadmirror.intel.com/" +
      id +
      "/Release_notes_" +
      version +
      "-Public-Client.pdf",
    {
      headers: { Range: "bytes=0-1023" },
      redirect: "error",
      signal: AbortSignal.timeout(5000),
    },
  );
  const reader = notes.body?.getReader();
  if (!reader) return null;
  try {
    if (!notes.ok) return null;
    const prefix = (await reader.read()).value;
    if (!prefix || new TextDecoder().decode(prefix.subarray(0, 5)) !== "%PDF-")
      return null;
    return true;
  } finally {
    await reader.cancel().catch(() => {});
  }
}

const sources = {
  nvidia_gpu: async (headers) => {
    const nvUrl =
      "https://gfwsl.geforce.com/services_toolkit/services/com/nvidia/services/AjaxDriverService.php?func=DriverManualLookup&psid=120&pfid=929&osID=57&languageCode=1033&isWHQL=0&dch=1&sort1=0&numberOfResults=2";
    const res = await download(nvUrl, headers);
    const data = await res.json();
    const info = data?.IDS?.[0]?.downloadInfo;
    if (info && info.Version) {
      const parsedDate = Date.parse(info.ReleaseDateTime || "");
      const releaseTs = Number.isNaN(parsedDate)
        ? null
        : Math.floor(parsedDate / 1000);
      const isHotfix = info.IsHotfix === "1" || /hotfix/i.test(info.Name || "");
      return {
        version: String(info.Version).trim(),
        release_ts: releaseTs,
        is_hotfix: isHotfix,
      };
    }
  },
  amd_gpu: async (headers) => {
    const amdGpuUrl =
      "https://www.amd.com/en/support/downloads/drivers.html/graphics/radeon-rx/radeon-rx-7000-series/amd-radeon-rx-7900-xtx.html";
    const res = await download(amdGpuUrl, headers);
    const html = await res.text();
    const verMatch = html.match(/Adrenalin\s+(\d+\.\d+\.\d+)/i);
    if (verMatch) {
      const dateMatch = html.match(/Release Date[^0-9]*(\d{4}-\d{2}-\d{2})/i);
      const releaseTs = dateMatch
        ? Math.floor(Date.parse(dateMatch[1]) / 1000)
        : null;
      return {
        version: verMatch[1],
        release_ts: releaseTs || null,
        is_hotfix: false,
      };
    }
  },
  amd_chipset: async (headers) => {
    const amdChipUrl =
      "https://www.amd.com/en/support/downloads/drivers.html/chipsets/am5/x670e.html";
    const res = await download(amdChipUrl, headers);
    const html = await res.text();
    const verMatch = html.match(
      /AMD Chipset Drivers[\s\S]{0,400}?(\d+\.\d+\.\d+\.\d+)/i,
    );
    if (verMatch) {
      const dateMatch = html.match(/Release Date[^0-9]*(\d{4}-\d{2}-\d{2})/i);
      const releaseTs = dateMatch
        ? Math.floor(Date.parse(dateMatch[1]) / 1000)
        : null;
      return {
        version: verMatch[1],
        release_ts: releaseTs || null,
        is_hotfix: false,
      };
    }
  },
  intel_chipset: fetchIntel,
};

async function download(url, headers) {
  const response = await fetch(url, {
    headers,
    signal: AbortSignal.timeout(5000),
  });
  if (!response.ok) {
    throw new Error("Driver source unavailable");
  }
  return response;
}

const CACHE_TTL = 6 * 3600;
let refreshing;
let retryAfter = 0;
async function refreshDrivers(env, now, cache, keys) {
  const updates = [];
  await Promise.all(
    keys.map(async (key) => {
      let item;
      try {
        item = await sources[key]({
          "User-Agent":
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36",
          "Accept-Language": "en-US,en;q=0.9",
        });
      } catch {
        /* Retain the last known version on upstream failures. */
      }
      if (!item || !/^\d+(\.\d+){1,5}$/.test(item.version)) {
        console.warn("No driver data", key);
        return;
      }
      const old = cache[key];
      if (
        key === "intel_chipset" &&
        old &&
        compareVersions(item.version, old.version) < 0
      )
        return;
      const ts =
        item.release_ts ||
        (old?.version === item.version ? old.release_ts : now);
      const entry = { ...item, release_ts: ts, updated_at: now };
      updates.push([key, entry]);
    }),
  );
  if (updates.length) {
    await env.DB.batch(
      updates.map(([key, item]) =>
        env.DB.prepare(
          "INSERT OR REPLACE INTO driver_cache (key,version,release_ts,is_hotfix,updated_at) VALUES (?,?,?,?,?)",
        ).bind(key, item.version, item.release_ts, Number(item.is_hotfix), now),
      ),
    );
    for (const [key, item] of updates) cache[key] = item;
  }
  return cache;
}

function compareVersions(a, b) {
  const x = a.split(".").map(Number),
    y = b.split(".").map(Number);
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const delta = (x[i] || 0) - (y[i] || 0);
    if (delta) return delta;
  }
  return 0;
}

async function getLatestDrivers(env, now, cron) {
  const { results } = await env.DB.prepare(
    "SELECT key,version,release_ts,is_hotfix,updated_at FROM driver_cache",
  ).all();
  const cache = Object.fromEntries(
    Object.keys(sources).map((key) => [key, null]),
  );
  for (const { key, ...item } of results) {
    if (Object.hasOwn(cache, key))
      cache[key] = { ...item, is_hotfix: Boolean(item.is_hotfix) };
  }
  const stale = Object.keys(cache).filter(
    (k) => !cache[k] || now - cache[k].updated_at >= CACHE_TTL,
  );
  if (!stale.length) return cache;
  const cold = !Object.values(cache).some(Boolean);
  // Only fill a missing Intel entry on demand. Normal refreshes run on cron.
  const missingIntel = !cache.intel_chipset;
  if (!cron && !cold && !missingIntel) return cache;
  if (!refreshing && now >= retryAfter) {
    retryAfter = now + 300;
    refreshing = refreshDrivers(
      env,
      now,
      cache,
      cron || cold ? stale : ["intel_chipset"],
    ).finally(() => {
      refreshing = undefined;
    });
  }
  return refreshing || cache;
}

// Only a fixed refresh signal travels over the socket. Summaries use authenticated HTTPS.
export class DeviceHub {
  constructor(ctx) {
    this.ctx = ctx;
  }
  fetch(req) {
    const tag = new URL(req.url).pathname.slice(1);
    const sockets = this.ctx.getWebSockets(tag);
    if (req.headers.get("Upgrade") === "websocket") {
      const [client, server] = Object.values(new WebSocketPair());
      for (const ws of sockets) ws.close(1000, "Reconnected");
      this.ctx.acceptWebSocket(server, [tag]);
      return new Response(null, { status: 101, webSocket: client });
    }
    for (const ws of sockets) {
      try {
        ws.send("refresh");
        return json(true);
      } catch {}
    }
    return json(false);
  }
  webSocketMessage(ws) {
    ws.close(1008, "Receive only");
  }
  webSocketClose(ws, code) {
    ws.close(code === 1000 ? 1000 : 1001);
  }
  webSocketError(ws) {
    ws.close(1011);
  }
}
function summary(data) {
  const num = (x) => (Number.isSafeInteger(x) && x >= 0 ? x : null);
  const list = (v, n) => (Array.isArray(v) ? v.slice(0, n) : []);
  const label = (x) =>
    typeof x === "string" && !/[\\/:]/.test(x) ? clean(x, 100) : "";
  return {
    version: label(data.version),
    build: num(data.build),
    uptime: num(data.uptime),
    battery: num(data.battery),
    days: num(data.days),
    last: num(data.last),
    drivers: label(data.drivers),
    backup: label(data.backup),
    disks: list(data.disks, 16).map((x) => ({
      name: label(x.name),
      ok: x.ok === true,
    })),
    volumes: list(data.volumes, 26).map((x) => ({
      drive: /^[A-Z]:?$/.test(x.drive) ? x.drive : "",
      total: num(x.total),
      free: num(x.free),
    })),
    events: list(data.events, 3).map((x) => ({
      code: num(x.code),
      at: num(x.at),
    })),
  };
}
async function devices(req, env, op, now) {
  const token = req.headers.get("X-Device-Token");
  if (
    !token ||
    token.length > 128 ||
    (op !== "socket" && req.method !== "POST")
  )
    return unauthorized();
  const db = env.DB;
  const me = await db
    .prepare(
      "SELECT d.chat_id,d.name,s.* FROM devices d LEFT JOIN sharing s USING(device_token) WHERE d.device_token=?",
    )
    .bind(token)
    .first();
  if (!me) return unauthorized();
  if (op === "disable") {
    await db
      .prepare("DELETE FROM sharing WHERE device_token=?")
      .bind(token)
      .run();
    return json({ approved: false });
  }
  if (op === "enable" && !me.approved) {
    const nonce = crypto.randomUUID();
    const result = await db
      .prepare(
        "INSERT INTO sharing(device_token,nonce,started) VALUES(?,?,?) ON CONFLICT(device_token) DO UPDATE SET nonce=excluded.nonce,started=excluded.started WHERE approved=0 AND started<=?",
      )
      .bind(token, nonce, now, now - 60)
      .run();
    if (result.meta.changes) {
      try {
        await sendTelegram(
          env,
          me.chat_id,
          "Разрешить ПК <b>" +
            escapeHtml(me.name) +
            "</b> обмен сводками с другими подтверждёнными ПК этого аккаунта? Срок запроса — 10 минут.",
          {
            inline_keyboard: [
              [
                { text: "Разрешить", callback_data: "allow:" + nonce },
                { text: "Отказать", callback_data: "stop:" + nonce },
              ],
            ],
          },
        );
      } catch (e) {
        await db
          .prepare("DELETE FROM sharing WHERE nonce=? AND approved=0")
          .bind(nonce)
          .run();
        throw e;
      }
    }
    return json({ approved: false, pending: true });
  }
  if (!me.approved)
    return op === "list"
      ? json({ approved: false, pending: !!me.nonce && now - me.started < 600 })
      : unauthorized();
  const hub = () => env.HUB.get(env.HUB.idFromName(String(me.chat_id)));
  if (op === "socket" && req.headers.get("Upgrade") === "websocket")
    return hub().fetch("https://hub/" + me.nonce, {
      headers: { Upgrade: "websocket" },
    });
  if (op === "snapshot") {
    const data = await readBody(req);
    if (!data || !Number.isSafeInteger(data.uptime))
      return new Response("Invalid snapshot", { status: 400 });
    const res = await db
      .prepare(
        "UPDATE sharing SET summary=?,updated=? WHERE device_token=? AND nonce=? AND approved=1",
      )
      .bind(JSON.stringify(summary(data)), Date.now(), token, me.nonce)
      .run();
    return res.meta.changes ? json({ approved: true }) : unauthorized();
  }
  if (!["list", "refresh", "enable"].includes(op)) return unauthorized();
  const rows = (
    await db
      .prepare(
        "SELECT d.*,s.nonce,s.updated,s.summary FROM devices d JOIN sharing s USING(device_token) WHERE d.chat_id=? AND s.approved=1 AND EXISTS(SELECT 1 FROM sharing WHERE device_token=? AND approved=1 AND nonce=?) ORDER BY d.last_seen DESC LIMIT 3",
      )
      .bind(me.chat_id, token, me.nonce)
      .all()
  ).results;
  const target = op === "refresh" ? (await readBody(req))?.id : null;
  const items = await Promise.all(
    rows.map(async (r) => {
      const id = await deviceId(r.device_token);
      let sent = null;
      if (op === "refresh" && (target === "" || target === id)) {
        const res = await db
          .prepare(
            "UPDATE sharing SET requested=? WHERE nonce=? AND approved=1 AND requested<=?",
          )
          .bind(now, r.nonce, now - 10)
          .run();
        if (res.meta.changes)
          sent = await (await hub().fetch("https://hub/" + r.nonce)).json();
      }
      return {
        id,
        name: r.name,
        local: r.device_token === token,
        online:
          r.notified !== 1 &&
          now - r.last_seen <= r.heartbeat_minutes * 60 + GRACE_SECONDS,
        seen: r.last_seen,
        minutes: r.heartbeat_minutes,
        silent: !r.offline_alerts,
        updated: r.updated,
        summary: JSON.parse(r.summary),
        sent,
      };
    }),
  );
  return json({ approved: true, items });
}
