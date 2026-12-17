//! Runs one exported function of a plugin in a fresh QuickJS sandbox.
//!
//! Each call gets its own runtime on its own OS thread: no state leaks between
//! calls, a runaway script is interrupted, and blocking host calls never run on
//! an async executor thread. Host functions take and return JSON strings; the
//! prelude turns them into the frozen `globalThis.host` object.

use crate::{chat, http, manifest::Manifest, oauth, secrets, ws, Services};
use harness_privacy::network::{self, Purpose};
use rquickjs::{Context, Function, Module, Object, Promise, Runtime};
use serde_json::{json, Map, Value};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) const BUDGET: Duration = Duration::from_secs(60);
const AFTER_HOST_CALL: Duration = Duration::from_secs(15);
const MEMORY: usize = 64 * 1024 * 1024;
const STACK: usize = 1024 * 1024;

#[derive(Clone)]
pub(crate) struct Env {
    pub manifest: Manifest,
    pub source: String,
    pub data_dir: PathBuf,
    pub secrets: Arc<dyn secrets::SecretStore>,
    pub services: Arc<dyn Services>,
    pub overrides: HashMap<String, String>,
    pub oauth_lock: Arc<Mutex<()>>,
    pub budget: Duration,
    pub chats: Arc<chat::Chats>,
    /// Set for a listener: the person asked it to stop.
    pub stop: Option<Arc<AtomicBool>>,
    pub egress: Egress,
}

/// Who started this run of the plugin, for its outgoing requests.
#[derive(Clone, Default)]
pub(crate) struct Egress {
    /// "status", "action connect", "listen", a tool name…
    pub via: String,
    /// The person asked for this (an approved tool, an action, a listener they started): it may
    /// send private values. Otherwise a request carrying one is refused.
    pub reviewed: bool,
    /// The chat the call came from, for values masked there.
    pub session: String,
}

impl Env {
    pub(crate) fn via(mut self, via: &str, reviewed: bool, session: &str) -> Self {
        self.egress = Egress { via: via.to_string(), reviewed, session: session.to_string() };
        self
    }

    /// Checks one `host.http` request and writes it to `egress.jsonl`. Values are never written.
    fn send_check(&self, request: &http::Request) -> Result<(), String> {
        use harness_privacy::egress;
        let body = request.body.as_deref().unwrap_or_default();
        let mut found = egress::url_kinds(&request.url);
        found.extend(egress::kinds(body));
        if !self.egress.session.is_empty() {
            let text = format!("{}\n{body}", egress::url_text(&request.url));
            found.extend(self.services.known(&self.egress.session, &text));
        }
        network::allow(Purpose::Plugin, &request.url, &self.manifest.id)?;
        let blocked = !found.is_empty() && !self.egress.reviewed;
        network::record(network::Entry {
            purpose: Some(Purpose::Plugin),
            target: network::host(&request.url),
            via: format!("{} · {}", self.manifest.id, self.egress.via),
            bytes: (request.url.len() + body.len()) as u64,
            kinds: found.iter().map(|k| k.label().to_string()).collect(),
            outcome: if blocked { "blocked" } else { "sent" }.into(),
            ..Default::default()
        });
        let origin = url::Url::parse(&request.url).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
        crate::record_at(
            &self.data_dir.join("egress.jsonl"),
            json!({
                "at": crate::now(),
                "via": self.egress.via,
                "origin": origin,
                "method": request.method.as_deref().unwrap_or("GET").to_ascii_uppercase(),
                "bytes": request.url.len() + body.len(),
                "kinds": found.iter().map(|k| k.label()).collect::<Vec<_>>(),
                "outcome": if blocked { "blocked" } else { "sent" },
            }),
        );
        if blocked {
            return Err(format!(
                "Chưa gửi: yêu cầu tới {origin} có thông tin riêng tư ({}) mà thao tác này chưa được người dùng duyệt.",
                egress::describe(&found)
            ));
        }
        Ok(())
    }
}

struct Shared {
    env: Env,
    client: reqwest::blocking::Client,
    deadline: Arc<Mutex<Instant>>,
    sockets: RefCell<ws::Sockets>,
    /// `host.chat.start` answers being computed on their own threads.
    jobs: RefCell<(u32, HashMap<u32, std::sync::mpsc::Receiver<Result<Value, String>>>)>,
}

const MAX_JOBS: usize = 3;

impl Shared {
    fn config_path(&self) -> PathBuf {
        self.env.data_dir.join("config.json")
    }

    fn config(&self) -> Map<String, Value> {
        std::fs::read(self.config_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save_config(&self, config: &Map<String, Value>) -> Result<(), String> {
        std::fs::create_dir_all(&self.env.data_dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
        if text.len() > 256 * 1024 {
            return Err("Cấu hình plugin quá lớn.".into());
        }
        let temp = self.env.data_dir.join("config.json.tmp");
        std::fs::write(&temp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, self.config_path()).map_err(|e| e.to_string())
    }

    fn need(&self, allowed: bool, what: &str) -> Result<(), String> {
        if allowed {
            Ok(())
        } else {
            Err(format!("Plugin chưa khai quyền {what} trong plugin.json."))
        }
    }

    fn secret_key(&self, key: &str) -> Result<String, String> {
        if key.is_empty() || key.len() > 64 || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)) {
            return Err("Khoá bí mật không hợp lệ.".into());
        }
        Ok(secrets::name(&self.env.manifest.id, key))
    }

    /// Relay URLs must come from a `url` setting the person entered.
    fn relay(&self, setting: &str) -> Result<String, String> {
        let declared = self
            .env
            .manifest
            .setting(setting)
            .is_some_and(|s| s.kind == crate::manifest::SettingKind::Url);
        if !declared {
            return Err("Relay phải là một cài đặt kiểu url của plugin.".into());
        }
        self.config()
            .get(setting)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| "Nhập địa chỉ relay trong cài đặt plugin.".into())
    }

    fn call(&self, name: &str, input: Value) -> Result<Value, String> {
        let permissions = &self.env.manifest.permissions;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        // Calls that reach another machine: none in local-only mode (harness_privacy::network).
        let plugin = &self.env.manifest.id;
        match name {
            "pkce" | "relayLogin" => network::allow(Purpose::SignIn, &format!("plugin {plugin}"), plugin)?,
            "relayPost" => network::allow(Purpose::Plugin, &format!("relay {plugin}"), plugin)?,
            "wsConnect" => network::connect(Purpose::Plugin, &text(&input), plugin)?,
            _ => {}
        }
        let result = match name {
            "fetch" => {
                let request: http::Request = serde_json::from_value(input).map_err(|e| e.to_string())?;
                // Only declared origins (checked again in fetch); then private values.
                http::allowed_url(&request.url, &permissions.http, &self.env.overrides)?;
                self.env.send_check(&request)?;
                http::fetch(&self.client, request, &permissions.http, &self.env.overrides)
            }
            "secretGet" => {
                self.need(permissions.secrets, "secrets")?;
                Ok(json!(self.env.secrets.get(&self.secret_key(&text(&input))?)?))
            }
            "secretSet" => {
                self.need(permissions.secrets, "secrets")?;
                let value = text(&input["v"]);
                let key = self.secret_key(&text(&input["k"]))?;
                if value.is_empty() {
                    self.env.secrets.delete(&key)?;
                } else {
                    self.env.secrets.set(&key, &value)?;
                }
                Ok(Value::Null)
            }
            "secretDelete" => {
                self.need(permissions.secrets, "secrets")?;
                self.env.secrets.delete(&self.secret_key(&text(&input))?)?;
                Ok(Value::Null)
            }
            "configGet" => Ok(self.config().get(&text(&input)).cloned().unwrap_or(Value::Null)),
            "configAll" => Ok(Value::Object(self.config())),
            "configSet" => {
                let key = text(&input["k"]);
                if key.is_empty() || key.len() > 64 {
                    return Err("Khoá cấu hình không hợp lệ.".into());
                }
                let mut config = self.config();
                match &input["v"] {
                    Value::Null => config.remove(&key),
                    value => config.insert(key, value.clone()),
                };
                self.save_config(&config)?;
                Ok(Value::Null)
            }
            "pkce" => {
                self.need(permissions.oauth, "oauth")?;
                let options: oauth::Pkce = serde_json::from_value(input).map_err(|e| e.to_string())?;
                let _guard = self
                    .env
                    .oauth_lock
                    .try_lock()
                    .map_err(|_| "Đang có một lượt đăng nhập. Hãy hoàn tất lượt đó.")?;
                let check = |url: &str| http::allowed_url(url, &permissions.http, &self.env.overrides);
                let open = |url: &str| self.env.services.open_url(url);
                oauth::pkce(&self.env.manifest.id, options, &check, &open)
            }
            "relayLogin" => {
                self.need(permissions.oauth, "oauth")?;
                let relay = self.relay(&text(&input["setting"]))?;
                let path = input["callbackPath"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("/oauth/{}/callback", self.env.manifest.id));
                let _guard = self
                    .env
                    .oauth_lock
                    .try_lock()
                    .map_err(|_| "Đang có một lượt đăng nhập. Hãy hoàn tất lượt đó.")?;
                let open = |url: &str| self.env.services.open_url(url);
                oauth::relay_login(&relay, &path, &open)
            }
            "relayPost" => {
                self.need(permissions.oauth, "oauth")?;
                let relay = self.relay(&text(&input["setting"]))?;
                oauth::relay_post(&relay, &text(&input["path"]), &input["body"])
            }
            "draft" => {
                self.need(permissions.llm, "llm")?;
                let system = text(&input["system"]);
                let prompt = text(&input["prompt"]);
                if prompt.trim().is_empty() || prompt.len() > 64_000 || system.len() > 8_000 {
                    return Err("Yêu cầu soạn thảo trống hoặc quá dài.".into());
                }
                Ok(json!(self.env.services.draft(&system, &prompt)?))
            }
            "open" => {
                let url = text(&input);
                let parsed = url::Url::parse(&url).map_err(|_| "Địa chỉ không hợp lệ.")?;
                if parsed.scheme() != "https" {
                    return Err("Chỉ mở được địa chỉ HTTPS.".into());
                }
                self.env.services.open_url(parsed.as_str())?;
                Ok(Value::Null)
            }
            "log" => {
                let message: String = text(&input).chars().take(500).collect();
                self.env.services.log(&self.env.manifest.id, &message);
                Ok(Value::Null)
            }
            "uuid" => Ok(json!(uuid::Uuid::new_v4().to_string())),
            "wsConnect" => {
                let url = ws::allowed_url(&text(&input), &permissions.ws, &self.env.overrides)?;
                self.sockets.borrow_mut().connect(url)
            }
            "wsSend" => self.sockets.borrow_mut().send(&input["h"], input["text"].as_str().unwrap_or_default()),
            "wsRecv" => {
                let wait = input["timeout"].as_u64().unwrap_or(ws::MAX_WAIT);
                self.sockets.borrow_mut().recv(&input["h"], wait, self.env.stop.as_deref())
            }
            "wsClose" => self.sockets.borrow_mut().close(&input["h"], input["code"].as_u64().unwrap_or(1000) as u16),
            "stopping" => Ok(json!(self.env.stop.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst)))),
            "chat" => {
                self.need(permissions.chat, "chat")?;
                let ask: chat::Ask = serde_json::from_value(input).map_err(|_| "Tham số host.chat không hợp lệ.")?;
                self.env.chats.ask(&self.env.manifest.id, ask, self.env.services.as_ref())
            }
            "chatStart" => {
                self.need(permissions.chat, "chat")?;
                let ask: chat::Ask = serde_json::from_value(input).map_err(|_| "Tham số host.chat không hợp lệ.")?;
                let mut jobs = self.jobs.borrow_mut();
                if jobs.1.len() >= MAX_JOBS {
                    return Err("Đang có quá nhiều câu hỏi chờ model.".into());
                }
                let (chats, services, plugin) = (self.env.chats.clone(), self.env.services.clone(), self.env.manifest.id.clone());
                let (sender, receiver) = std::sync::mpsc::channel();
                std::thread::Builder::new()
                    .name(format!("plugin-{plugin}-chat"))
                    .spawn(move || {
                        let _ = sender.send(chats.ask(&plugin, ask, services.as_ref()));
                    })
                    .map_err(|_| "Không khởi chạy được lượt hỏi model.")?;
                jobs.0 += 1;
                let id = jobs.0;
                jobs.1.insert(id, receiver);
                Ok(json!(id))
            }
            "chatResult" => {
                let id = input.as_u64().and_then(|v| u32::try_from(v).ok()).ok_or("Mã lượt hỏi không hợp lệ.")?;
                let mut jobs = self.jobs.borrow_mut();
                let receiver = jobs.1.get(&id).ok_or("Không có lượt hỏi này.")?;
                match receiver.try_recv() {
                    Err(std::sync::mpsc::TryRecvError::Empty) => Ok(json!({"pending": true})),
                    done => {
                        jobs.1.remove(&id);
                        Ok(match done {
                            Ok(Ok(answer)) => answer,
                            Ok(Err(error)) => json!({"error": error}),
                            Err(_) => json!({"error": "Lượt hỏi model dừng bất thường."}),
                        })
                    }
                }
            }
            "sleep" => {
                let until = Instant::now() + Duration::from_millis(input.as_u64().unwrap_or(0).min(ws::MAX_WAIT));
                loop {
                    if self.env.stop.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst)) {
                        break Ok(json!(true));
                    }
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break Ok(json!(false));
                    }
                    std::thread::sleep(left.min(Duration::from_millis(250)));
                }
            }
            other => Err(format!("Host API không có {other}.")),
        };
        // Time spent waiting on the network or the person is not script time.
        let mut deadline = self.deadline.lock().unwrap();
        *deadline = (*deadline).max(Instant::now() + AFTER_HOST_CALL);
        result
    }
}

const HOST_FUNCTIONS: &[&str] = &[
    "fetch", "secretGet", "secretSet", "secretDelete", "configGet", "configAll", "configSet",
    "pkce", "relayLogin", "relayPost", "draft", "open", "log", "uuid",
    "wsConnect", "wsSend", "wsRecv", "wsClose", "stopping", "chat", "chatStart", "chatResult", "sleep",
];

const PRELUDE: &str = r#"
(() => {
  const raw = globalThis.__h;
  delete globalThis.__h;
  const call = (name, arg) => {
    const reply = JSON.parse(raw[name](JSON.stringify(arg === undefined ? null : arg)));
    if ("e" in reply) throw new Error(reply.e);
    return reply.v;
  };
  const parse = (text) => {
    if (!text) return null;
    try { return JSON.parse(text); } catch { throw new Error("Phản hồi từ nhà cung cấp không hợp lệ."); }
  };
  globalThis.host = Object.freeze({
    http: Object.freeze({
      fetch: (url, options = {}) => call("fetch", { ...options, url }),
      json: (url, options = {}) => parse(call("fetch", { ...options, url, check: true }).body),
    }),
    secrets: Object.freeze({
      get: (key) => call("secretGet", key),
      set: (key, value) => call("secretSet", { k: key, v: value }),
      delete: (key) => call("secretDelete", key),
    }),
    config: Object.freeze({
      get: (key) => call("configGet", key),
      set: (key, value) => call("configSet", { k: key, v: value === undefined ? null : value }),
      all: () => call("configAll"),
    }),
    oauth: Object.freeze({
      pkce: (options) => call("pkce", options),
      relayLogin: (options) => call("relayLogin", options),
      relayPost: (options) => call("relayPost", options),
    }),
    llm: Object.freeze({ draft: (options) => call("draft", options) }),
    ws: Object.freeze({
      connect: (url) => call("wsConnect", String(url)),
      send: (handle, text) => call("wsSend", { h: handle, text: String(text) }),
      recv: (handle, timeoutMs) => call("wsRecv", { h: handle, timeout: timeoutMs }),
      close: (handle, code) => call("wsClose", { h: handle, code }),
    }),
    chat: Object.freeze({
      ask: (options) => call("chat", options),
      start: (options) => call("chatStart", options),
      result: (id) => call("chatResult", id),
    }),
    stopping: () => call("stopping"),
    sleep: (ms) => call("sleep", ms),
    openUrl: (url) => call("open", url),
    log: (message) => call("log", String(message)),
    uuid: () => call("uuid"),
    form: (fields) => Object.entries(fields)
      .filter(([, value]) => value !== undefined && value !== null)
      .map(([key, value]) => encodeURIComponent(key) + "=" + encodeURIComponent(String(value)))
      .join("&"),
  });
})();
"#;

const RUNNER: &str = r#"
(async () => {
  const input = JSON.parse(globalThis.__input);
  delete globalThis.__input;
  const fn = globalThis.__exports[input.fn];
  if (typeof fn !== "function") {
    if (input.optional) return JSON.stringify({ missing: true });
    throw new Error("Plugin chưa có hàm " + input.fn + ".");
  }
  const value = await fn(...input.args);
  return JSON.stringify({ value: value === undefined ? null : value });
})()
"#;

fn message(ctx: &rquickjs::Ctx<'_>, error: rquickjs::Error, deadline: &Mutex<Instant>) -> String {
    if Instant::now() > *deadline.lock().unwrap() {
        return "Plugin chạy quá thời gian cho phép.".into();
    }
    if let rquickjs::Error::Exception = error {
        let value = ctx.catch();
        if let Some(object) = value.as_object() {
            if let Ok(text) = object.get::<_, String>("message") {
                return text;
            }
        }
        if let Some(text) = value.as_string().and_then(|s| s.to_string().ok()) {
            return text;
        }
        return "Plugin báo lỗi không rõ.".into();
    }
    format!("Lỗi khi chạy plugin: {error}")
}

/// Loads the module without running any export and lists the functions it exports.
/// Host calls fail here, so code that reaches the network at load time is reported.
pub(crate) fn exports(manifest: &Manifest, source: &str) -> Result<Vec<String>, String> {
    let (entry, source) = (manifest.entry.clone(), source.to_string());
    std::thread::Builder::new()
        .name("plugin-check".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let deadline = Arc::new(Mutex::new(Instant::now() + Duration::from_secs(5)));
            let runtime = Runtime::new().map_err(|e| e.to_string())?;
            runtime.set_memory_limit(MEMORY);
            runtime.set_max_stack_size(STACK);
            let watch = deadline.clone();
            runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > *watch.lock().unwrap())));
            let context = Context::full(&runtime).map_err(|e| e.to_string())?;
            context.with(|ctx| -> Result<Vec<String>, String> {
                let fail = |error| message(&ctx, error, &deadline);
                let raw = Object::new(ctx.clone()).map_err(fail)?;
                for name in HOST_FUNCTIONS {
                    let function = Function::new(ctx.clone(), move |_: String| -> String {
                        json!({"e": format!("host.{name} không chạy khi nạp plugin; gọi trong hàm export.")}).to_string()
                    })
                    .map_err(fail)?;
                    raw.set(*name, function).map_err(fail)?;
                }
                ctx.globals().set("__h", raw).map_err(fail)?;
                ctx.eval::<(), _>(PRELUDE).map_err(fail)?;
                let declared = Module::declare(ctx.clone(), entry, source).map_err(fail)?;
                let (module, done) = declared.eval().map_err(fail)?;
                done.finish::<()>().map_err(fail)?;
                let namespace = module.namespace().map_err(fail)?;
                let mut names = Vec::new();
                for key in namespace.keys::<String>() {
                    let key = key.map_err(fail)?;
                    let value: rquickjs::Value = namespace.get(&key).map_err(fail)?;
                    if value.is_function() {
                        names.push(key);
                    }
                }
                names.sort();
                Ok(names)
            })
        })
        .map_err(|_| "Không khởi chạy được bộ kiểm tra plugin.".to_string())?
        .join()
        .map_err(|_| "Bộ kiểm tra plugin dừng bất thường.".to_string())?
}

/// Calls `function(...args)` exported by the plugin. `Ok(None)` when the
/// function is optional and the plugin does not export it.
pub(crate) fn invoke(env: Env, function: &str, args: Vec<Value>, optional: bool) -> Result<Option<Value>, String> {
    let input = json!({"fn": function, "args": args, "optional": optional}).to_string();
    std::thread::Builder::new()
        .name(format!("plugin-{}", env.manifest.id))
        .stack_size(8 * 1024 * 1024)
        .spawn(move || run(env, input))
        .map_err(|_| "Không khởi chạy được plugin.".to_string())?
        .join()
        .map_err(|_| "Plugin dừng bất thường.".to_string())?
}

/// Starts `function(...args)` on its own thread and returns at once: a listener.
pub(crate) fn spawn(env: Env, function: &str, args: Vec<Value>) -> Result<std::thread::JoinHandle<Result<Option<Value>, String>>, String> {
    let input = json!({"fn": function, "args": args, "optional": false}).to_string();
    std::thread::Builder::new()
        .name(format!("plugin-{}-listen", env.manifest.id))
        .stack_size(8 * 1024 * 1024)
        .spawn(move || run(env, input))
        .map_err(|_| "Không khởi chạy được plugin.".to_string())
}

fn run(env: Env, input: String) -> Result<Option<Value>, String> {
    let deadline = Arc::new(Mutex::new(Instant::now() + env.budget));
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    let watch = deadline.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > *watch.lock().unwrap())));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let shared = Rc::new(Shared {
        env: env.clone(),
        client: http::client()?,
        deadline: deadline.clone(),
        sockets: RefCell::new(ws::Sockets::default()),
        jobs: RefCell::new((0, HashMap::new())),
    });
    context.with(|ctx| -> Result<Option<Value>, String> {
        let fail = |error| message(&ctx, error, &deadline);
        let raw = Object::new(ctx.clone()).map_err(fail)?;
        for name in HOST_FUNCTIONS {
            let shared = shared.clone();
            let function = Function::new(ctx.clone(), move |payload: String| -> String {
                let input = serde_json::from_str(&payload).unwrap_or(Value::Null);
                match shared.call(name, input) {
                    Ok(value) => json!({"v": value}).to_string(),
                    Err(error) => json!({"e": error}).to_string(),
                }
            })
            .map_err(fail)?;
            raw.set(*name, function).map_err(fail)?;
        }
        let globals = ctx.globals();
        globals.set("__h", raw).map_err(fail)?;
        ctx.eval::<(), _>(PRELUDE).map_err(fail)?;
        let declared = Module::declare(ctx.clone(), env.manifest.entry.clone(), env.source.clone()).map_err(fail)?;
        let (module, done) = declared.eval().map_err(fail)?;
        done.finish::<()>().map_err(fail)?;
        globals.set("__exports", module.namespace().map_err(fail)?).map_err(fail)?;
        globals.set("__input", input).map_err(fail)?;
        let promise: Promise = ctx.eval(RUNNER).map_err(fail)?;
        let output: String = promise.finish().map_err(fail)?;
        let parsed: Value = serde_json::from_str(&output).map_err(|_| "Plugin trả kết quả không đọc được.")?;
        if parsed["missing"] == true {
            return Ok(None);
        }
        Ok(Some(parsed["value"].clone()))
    })
}
