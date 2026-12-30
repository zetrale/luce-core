CREATE TABLE IF NOT EXISTS devices (
  device_token TEXT PRIMARY KEY, name TEXT NOT NULL, chat_id TEXT NOT NULL,
  last_seen INTEGER NOT NULL, notified INTEGER DEFAULT 0, offline_alerts INTEGER DEFAULT 0,
  heartbeat_minutes INTEGER NOT NULL DEFAULT 60 CHECK (heartbeat_minutes BETWEEN 1 AND 1440)
);
CREATE TABLE IF NOT EXISTS pairings (
  code TEXT PRIMARY KEY, device TEXT NOT NULL, chat_id TEXT, device_token TEXT, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS driver_cache (
  key TEXT PRIMARY KEY, version TEXT NOT NULL, release_ts INTEGER NOT NULL,
  is_hotfix INTEGER DEFAULT 0, updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS devices_chat_seen ON devices(chat_id,last_seen DESC);
CREATE INDEX IF NOT EXISTS pairings_expiry ON pairings(created_at);
CREATE INDEX IF NOT EXISTS devices_offline ON devices(last_seen) WHERE offline_alerts=1;
CREATE TABLE IF NOT EXISTS sharing (
 device_token TEXT PRIMARY KEY REFERENCES devices(device_token) ON DELETE CASCADE,
 nonce TEXT NOT NULL UNIQUE, started INTEGER NOT NULL, approved INTEGER NOT NULL DEFAULT 0,
 summary TEXT, updated INTEGER NOT NULL DEFAULT 0, requested INTEGER NOT NULL DEFAULT 0
);
