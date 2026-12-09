import { createServer } from "node:http";
import { createHash, randomBytes } from "node:crypto";

const {
  ATLASSIAN_CLIENT_ID: clientId,
  ATLASSIAN_CLIENT_SECRET: clientSecret,
  JIRA_RELAY_ORIGIN: origin,
  PORT = "8787",
} = process.env;
if (!clientId || !clientSecret || !origin) throw new Error("Configure ATLASSIAN_CLIENT_ID, ATLASSIAN_CLIENT_SECRET and JIRA_RELAY_ORIGIN.");
const publicUrl = new URL(origin);
if (publicUrl.protocol !== "https:" || publicUrl.origin !== origin) throw new Error("JIRA_RELAY_ORIGIN must be an HTTPS origin without a trailing slash.");
const callback = origin + "/oauth/callback";
const tokenEndpoint = "https://auth.atlassian.com/oauth/token";
const tokenFormat = /^[A-Za-z0-9_-]{43}$/;
const pending = new Map();
const states = new Map();

function cleanPending(now) {
  for (const [challenge, grant] of pending) {
    if (grant.expires > now) continue;
    states.delete(grant.state);
    pending.delete(challenge);
  }
}

function send(res, status, body) {
  const text = typeof body === "string";
  res.writeHead(status, {
    "Content-Type": text ? "text/plain; charset=utf-8" : "application/json",
    "Cache-Control": "no-store",
    "Referrer-Policy": "no-referrer",
    "X-Content-Type-Options": "nosniff",
    "Content-Security-Policy": "default-src 'none'; frame-ancestors 'none'",
  });
  res.end(text ? body : JSON.stringify(body));
}

function browserReturn(res, grant, challenge, result) {
  const callbackUrl = new URL("http://127.0.0.1:" + grant.port + "/oauth/jira/callback");
  callbackUrl.search = new URLSearchParams({ state: challenge, ...result });
  res.writeHead(302, { Location: callbackUrl.href, "Cache-Control": "no-store", "Referrer-Policy": "no-referrer" });
  res.end();
}

async function readJson(req) {
  if (req.headers["content-type"]?.split(";")[0] !== "application/json") return null;
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > 4096) return null;
    chunks.push(chunk);
  }
  try { return JSON.parse(Buffer.concat(chunks).toString("utf8")); }
  catch { return null; }
}

async function exchange(fields) {
  const response = await fetch(tokenEndpoint, {
    method: "POST",
    redirect: "error",
    signal: AbortSignal.timeout(15_000),
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ client_id: clientId, client_secret: clientSecret, ...fields }),
  });
  if (!response.ok) throw new Error("Atlassian token exchange rejected");
  const { access_token, refresh_token, expires_in } = await response.json();
  if (typeof access_token !== "string" || typeof refresh_token !== "string" ||
      !Number.isSafeInteger(expires_in) || expires_in < 1) throw new Error("Invalid Atlassian token response");
  return { access_token, refresh_token, expires_in };
}

let refreshes = 0;
async function route(req, res) {
  const url = new URL(req.url, origin);
  cleanPending(Date.now());
  if (req.method === "GET" && url.pathname === "/oauth/start") {
    const challenge = url.searchParams.get("challenge");
    const port = Number(url.searchParams.get("port"));
    if (!tokenFormat.test(challenge ?? "") || pending.has(challenge) || !Number.isInteger(port) || port < 1024 || port > 65535) {
      return send(res, 400, "Invalid authorization request.");
    }
    if (pending.size >= 64) return send(res, 429, "Too many sign-ins. Try again shortly.");
    const state = randomBytes(32).toString("base64url");
    states.set(state, challenge);
    pending.set(challenge, { state, port, expires: Date.now() + 180_000 });
    const parameters = new URLSearchParams({
      audience: "api.atlassian.com", client_id: clientId,
      scope: "read:jira-work write:jira-work read:jira-user offline_access",
      redirect_uri: callback, response_type: "code", prompt: "consent", state,
    });
    res.writeHead(302, {
      Location: "https://auth.atlassian.com/authorize?" + parameters,
      "Cache-Control": "no-store", "Referrer-Policy": "no-referrer",
    });
    return res.end();
  }
  if (req.method === "GET" && url.pathname === "/oauth/callback") {
    const state = url.searchParams.get("state");
    const challenge = states.get(state);
    const grant = pending.get(challenge);
    if (!grant) return send(res, 400, "Invalid or expired sign-in.");
    states.delete(state);
    const code = url.searchParams.get("code");
    if (!code || url.searchParams.has("error")) {
      pending.delete(challenge);
      return browserReturn(res, grant, challenge, { error: "denied" });
    }
    try {
      grant.tokens = await exchange({ grant_type: "authorization_code", code, redirect_uri: callback });
      grant.handoff = randomBytes(32).toString("base64url");
      grant.expires = Date.now() + 30_000;
      return browserReturn(res, grant, challenge, { code: grant.handoff });
    } catch {
      pending.delete(challenge);
      return browserReturn(res, grant, challenge, { error: "exchange_failed" });
    }
  }
  if (req.method === "POST" && url.pathname === "/oauth/claim") {
    const { proof, handoff } = await readJson(req) ?? {};
    if (typeof proof !== "string" || !tokenFormat.test(proof) || typeof handoff !== "string" || !tokenFormat.test(handoff)) {
      return send(res, 400, { error: "invalid_proof" });
    }
    const challenge = createHash("sha256").update(proof).digest("base64url");
    const grant = pending.get(challenge);
    if (!grant?.tokens || grant.handoff !== handoff) return send(res, 403, { error: "invalid_grant" });
    pending.delete(challenge);
    states.delete(grant.state);
    return send(res, 200, grant.tokens);
  }
  if (req.method === "POST" && url.pathname === "/oauth/refresh") {
    if (refreshes >= 12) return send(res, 429, { error: "busy" });
    const { refreshToken } = await readJson(req) ?? {};
    if (typeof refreshToken !== "string" || refreshToken.length < 16 || refreshToken.length > 3000) {
      return send(res, 400, { error: "invalid_request" });
    }
    if (refreshes >= 12) return send(res, 429, { error: "busy" });
    refreshes++;
    try {
      return send(res, 200, await exchange({ grant_type: "refresh_token", refresh_token: refreshToken }));
    } catch {
      return send(res, 502, { error: "refresh_failed" });
    } finally { refreshes--; }
  }
  send(res, 404, { error: "not_found" });
}

const server = createServer({ requestTimeout: 15_000, headersTimeout: 10_000, maxHeaderSize: 8192 }, (req, res) => {
  route(req, res).catch(() => { if (!res.headersSent && !res.destroyed) send(res, 500, { error: "relay_failure" }); });
});
const expiry = setInterval(() => cleanPending(Date.now()), 15_000);
expiry.unref();
server.listen(Number(PORT), "127.0.0.1", () => console.log("Open Harness Jira OAuth relay is listening on loopback."));

