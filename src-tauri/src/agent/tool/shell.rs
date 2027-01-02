//! run_command: a PowerShell command in the project folder (after anomalyco/opencode's bash tool,
//! MIT; no code copied). Every command needs the user's approval (permission "shell"); it runs in
//! a Job Object, so the whole process tree ends on timeout or when the turn stops.

use super::*;
use crate::agent::arg;
use serde_json::Value;
use std::{path::Path, sync::OnceLock, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt};

const WARNING: &str = "Lệnh có đường dẫn ra ngoài thư mục dự án";

/// A command naming an absolute path, a network or home path, an environment variable or a parent
/// folder may reach outside the project; the approval card says so (it is not blocked).
pub(crate) fn reaches_outside(command: &str) -> bool {
    static OUTSIDE: OnceLock<regex::Regex> = OnceLock::new();
    OUTSIDE.get_or_init(|| regex::Regex::new(r#"(?i)(^|[\s'"(=,;])([a-z]:[\\/]|\\\\|~[\\/]|\$env:|\.\.([\\/\s'";]|$))"#).unwrap()).is_match(command)
}

/// Keeps the last `cap` bytes read from `reader`; true when the start was dropped.
async fn tail(reader: Option<impl AsyncRead + Unpin>, cap: usize) -> (Vec<u8>, bool) {
    let (mut kept, mut cut) = (Vec::new(), false);
    let Some(mut reader) = reader else { return (kept, cut) };
    let mut chunk = [0u8; 8192];
    while let Ok(read) = reader.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        kept.extend_from_slice(&chunk[..read]);
        if kept.len() > cap * 2 {
            kept.drain(..kept.len() - cap);
            cut = true;
        }
    }
    if kept.len() > cap {
        kept.drain(..kept.len() - cap);
        cut = true;
    }
    (kept, cut)
}

pub(super) fn text(bytes: &[u8], cut: bool) -> String {
    let text = String::from_utf8_lossy(bytes);
    // A cut may split the first character.
    let text = text.trim_start_matches('\u{FFFD}').trim_end();
    if cut { format!("(đã bỏ phần đầu)\n{text}") } else { text.to_string() }
}

/// The processes of one command, stopped on timeout and when the turn drops the command (Stop,
/// turn limit). The job ends every process in it (KILL_ON_JOB_CLOSE); Python from the Microsoft
/// Store starts its real process outside the job (measured 10/12), so the tree under the command
/// is also ended by parent link (`taskkill /T`).
pub(super) struct Processes {
    #[cfg(windows)]
    job: Option<isize>,
    pid: Option<u32>,
    /// The command ended by itself: its pid may be reused, so the tree is not killed.
    pub(super) ended: bool,
}

impl Processes {
    fn stop(&self) {
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()])
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
                .creation_flags(0x0800_0000).status();
        }
        #[cfg(windows)]
        if let Some(job) = self.job {
            crate::searxng::job::terminate_members(job);
        }
    }
}

impl Drop for Processes {
    fn drop(&mut self) {
        if !self.ended {
            self.stop();
        }
        #[cfg(windows)]
        if let Some(job) = self.job {
            crate::searxng::job::close(job);
        }
    }
}

/// Commands that start a server and never end on their own: they run in the background, where
/// before they only hung until the timeout (qwen3.5:4b ran python -m http.server three times in
/// one turn).
fn starts_server(command: &str) -> bool {
    static SERVER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    SERVER.get_or_init(|| regex::Regex::new(r"(?i)\bhttp\.server\b|SimpleHTTPServer|\b(npm|yarn|pnpm)\s+(run\s+)?(dev|start|serve|preview)\b|\bnpx\s+(serve|http-server|live-server)\b|\bnpx\s+vite(\s+(dev|serve|preview)\b|\s*$)|(^|[\s;&|])(live-server|http-server)\b|\bphp\s+-S\b|\bflask\s+run\b|\buvicorn\b|manage\.py\s+runserver").unwrap())
        .is_match(command)
}

/// PowerShell started with -EncodedCommand reports its own errors as CLIXML; the model gets the text.
pub(super) fn plain_stderr(err: &str) -> String {
    static RECORD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static CHAR: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if !err.contains("<S S=\"Error\">") {
        return err.to_string();
    }
    let record = RECORD.get_or_init(|| regex::Regex::new(r#"(?s)<S S="Error">(.*?)</S>"#).unwrap());
    let char = CHAR.get_or_init(|| regex::Regex::new(r"_x([0-9A-Fa-f]{4})_").unwrap());
    let text: String = record.captures_iter(err).map(|c| c[1].to_string()).collect();
    let text = char.replace_all(&text, |c: &regex::Captures| u32::from_str_radix(&c[1], 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default());
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&").replace("\r\n", "\n")
}

/// Starts `command` with PowerShell in `root`: stdin closed, UTF-8 output.
pub(super) fn spawn(root: &Path, command: &str) -> Result<(tokio::process::Child, Processes), String> {
    use base64::Engine;
    let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'\n{command}");
    // -EncodedCommand (UTF-16LE, base64) avoids every quoting problem of the command line.
    let encoded = base64::engine::general_purpose::STANDARD.encode(script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let mut process = tokio::process::Command::new("powershell.exe");
    process.args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .current_dir(root)
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUTF8", "1")
        // A background command is read while it runs.
        .env("PYTHONUNBUFFERED", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    process.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let child = process.spawn().map_err(|e| format!("Không chạy được PowerShell: {e}"))?;
    let processes = Processes {
        #[cfg(windows)]
        job: crate::searxng::job::create().filter(|job| child.id().is_some_and(|pid| crate::searxng::job::assign(*job, pid))),
        pid: child.id(),
        ended: false,
    };
    Ok((child, processes))
}

/// Runs `command` for at most `timeout`. Returns the exit code with the end of stdout and stderr
/// (each within `cap` bytes).
pub(crate) async fn run_command(root: &Path, command: &str, timeout: Duration, cap: usize) -> Result<String, String> {
    let (mut child, mut processes) = spawn(root, command)?;
    // The output is read apart from the wait, so a command stopped at its timeout still returns
    // what it printed.
    let readers = (tokio::spawn(tail(child.stdout.take(), cap)), tokio::spawn(tail(child.stderr.take(), cap)));
    let started = std::time::Instant::now();
    let status = tokio::time::timeout(timeout, child.wait()).await;
    match &status {
        Ok(_) => processes.ended = true,
        Err(_) => {
            processes.stop();
            let _ = child.start_kill();
        }
    }
    // The pipes close when every process holding them ends; one the command left running keeps
    // them open until the time is up, then the job is ended and what was read is returned.
    let collect = async { (readers.0.await.unwrap_or_default(), readers.1.await.unwrap_or_default()) };
    tokio::pin!(collect);
    let left = timeout.saturating_sub(started.elapsed()).max(Duration::from_secs(2));
    let ((out, out_cut), (err, err_cut)) = match tokio::time::timeout(left, &mut collect).await {
        Ok(output) => output,
        Err(_) => {
            #[cfg(windows)]
            if let Some(job) = processes.job {
                crate::searxng::job::terminate_members(job);
            }
            tokio::time::timeout(Duration::from_secs(3), collect).await.unwrap_or_default()
        }
    };
    let mut body = String::new();
    let out = text(&out, out_cut);
    if !out.is_empty() {
        body.push('\n');
        body.push_str(&out);
    }
    let err = plain_stderr(&text(&err, err_cut));
    if !err.is_empty() {
        body.push_str("\n--- stderr ---\n");
        body.push_str(&err);
    }
    let Ok(status) = status else {
        return Err(format!("Lệnh bị dừng sau {} giây. Đừng chạy lại y như vậy: lệnh chạy liên tục (máy chủ, chế độ theo dõi) hoặc chạy lâu thì đặt background=true.{body}", timeout.as_secs()));
    };
    let code = status.map_err(|e| format!("Không chờ được lệnh: {e}"))?.code().map_or("?".to_string(), |c| c.to_string());
    Ok(format!("Mã thoát: {code}{body}"))
}

pub(crate) struct Shell;

fn in_background(args: &Value) -> bool {
    args["background"] == true || args["background"] == "true" || starts_server(arg(args, "command"))
}

impl Tool for Shell {
    fn name(&self) -> &'static str { "run_command" }
    fn spec(&self) -> Value {
        function("run_command", "Chạy một lệnh PowerShell trong thư mục dự án, ví dụ python -m unittest, python app.py, npm test, cargo test; trả về mã thoát và kết quả. Máy chủ hoặc lệnh chạy lâu thì đặt background=true. Cần người dùng cho phép.",
            json!({"command":{"type":"string","description":"Lệnh cần chạy, ví dụ python -m unittest"},"timeout":{"type":"integer","description":"Giới hạn giây (mặc định 60, tối đa 300)"},"background":{"type":"boolean","description":"true: để lệnh chạy nền và làm tiếp việc khác"}}),
            &["command"])
    }
    fn title(&self, args: &Value) -> String { format!("{}: {}", if in_background(args) { "Chạy nền" } else { "Chạy lệnh" }, arg(args, "command")) }
    fn permission(&self, _args: &Value) -> &'static str { "shell" }
    fn resource(&self, args: &Value) -> String { arg(args, "command").to_string() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool { agent == "code" && workspace }
    fn prepare(&self, args: &Value, workspace: Option<&Path>) -> Result<Value, String> {
        let root = workspace.ok_or("Chọn thư mục làm việc trong Cài đặt.")?;
        let command = arg(args, "command");
        if command.is_empty() {
            return Err("Thiếu lệnh cần chạy.".into());
        }
        // A file name alone is not a command (llama3.2:3b "read" calc.py with run_command "calc.py";
        // PowerShell would open it in another program).
        let runnable = Path::new(command).extension().is_some_and(|e| ["ps1", "bat", "cmd", "exe"].contains(&e.to_string_lossy().to_lowercase().as_str()));
        if !command.contains(char::is_whitespace) && !runnable && crate::agent::workspace_path(root, "read_file", command).is_ok() {
            return Err(format!("{command} là tệp, không phải lệnh. Muốn xem nội dung thì dùng read_file với path=\"{command}\"; muốn chạy script Python thì dùng lệnh python {command}."));
        }
        let mut card = json!({"cwd": root.display().to_string(), "background": in_background(args)});
        if reaches_outside(command) {
            card["warning"] = json!(WARNING);
        }
        Ok(card)
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let root = ctx.workspace.ok_or("Chọn thư mục làm việc trong Cài đặt.")?;
            if in_background(args) {
                return jobs::start(root, arg(args, "command"), ctx.cap).await;
            }
            let seconds = args["timeout"].as_u64().unwrap_or(60).clamp(1, 300);
            run_command(root, arg(args, "command"), Duration::from_secs(seconds), ctx.cap).await
        })
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::agent::tool::Registry;
    use serde_json::json;
    use std::{path::PathBuf, time::{Duration, Instant}};

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A workspace with spaces and Vietnamese letters in its name.
    fn workspace() -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("lim-shell-{}", uuid::Uuid::new_v4()));
        let dir = base.join("lệnh có dấu cách");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("calc.py"), "print(1)\n").unwrap();
        (base, crate::agent::workspace_root(dir.to_str().unwrap()).unwrap())
    }

    fn command(root: &Path, text: &str, timeout: Duration, cap: usize) -> Result<String, String> {
        tauri::async_runtime::block_on(async { run_command(root, text, timeout, cap).await })
    }

    fn read_pid(root: &Path) -> u32 {
        let text = std::fs::read_to_string(root.join("pid.txt")).unwrap();
        text.trim_matches(|c: char| !c.is_ascii_digit()).parse().unwrap()
    }

    fn alive(pid: u32) -> bool {
        let out = std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
    }

    #[test]
    fn reports_exit_code_and_utf8_output() {
        let (base, root) = workspace();
        let out = command(&root, "python -c \"print('xin chào')\"; Write-Output 'dòng PowerShell'; exit 3", secs(30), 4000).unwrap();
        assert!(out.contains("Mã thoát: 3") && out.contains("xin chào") && out.contains("dòng PowerShell"), "{out}");
        let missing = command(&root, "no-such-program-xyz", secs(30), 4000).unwrap();
        assert!(missing.contains("--- stderr ---") && !missing.contains("Mã thoát: 0"), "{missing}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn input_prompts_do_not_hang() {
        let (base, root) = workspace();
        // It ends on its own (EOF), not at the timeout. No wall-clock bound: a cold PowerShell
        // on a CI runner takes ~25 s to start.
        let out = command(&root, "python -c \"input()\"", secs(120), 4000).unwrap();
        assert!(out.contains("EOFError") && !out.contains("Mã thoát: 0") && !out.contains("dừng sau"), "{out}");
        let _ = std::fs::remove_dir_all(base);
    }

    /// cmd.exe cannot start in a `\\?\` folder and falls back to C:\Windows (npm, .bat, .cmd).
    #[test]
    fn cmd_runs_in_the_project_folder() {
        let (base, root) = workspace();
        let out = command(&root, "cmd /c cd", secs(30), 4000).unwrap();
        let plain = root.display().to_string().trim_start_matches(r"\\?\").to_string();
        assert!(out.lines().any(|l| l.trim().eq_ignore_ascii_case(&plain)), "{out}");
        let _ = std::fs::remove_dir_all(base);
    }

    /// A command stopped at its timeout still returns what it printed (a hung test run, a server),
    /// and Python from the Microsoft Store (its real process escapes the job) is stopped too, on
    /// timeout and on Stop.
    #[test]
    fn timeout_keeps_the_output_and_stops_python() {
        let (base, root) = workspace();
        let server = "python -u -c \"import os; open('pid.txt','w').write(str(os.getpid())); print('đã chạy tới đây'); import time; time.sleep(60)\"";
        let started = Instant::now();
        let error = command(&root, server, secs(4), 4000).unwrap_err();
        assert!(error.contains("dừng sau 4 giây") && error.contains("đã chạy tới đây") && started.elapsed() < secs(12), "{error} {:?}", started.elapsed());
        assert!(error.contains("Đừng chạy lại") && error.contains("background=true"), "a command that never ends is not retried: {error}");
        std::thread::sleep(Duration::from_millis(500));
        assert!(!alive(read_pid(&root)), "python still running after the timeout");
        std::fs::remove_file(root.join("pid.txt")).unwrap();
        let _ = tauri::async_runtime::block_on(async { tokio::time::timeout(secs(4), run_command(&root, server, secs(60), 4000)).await });
        std::thread::sleep(Duration::from_millis(500));
        assert!(!alive(read_pid(&root)), "python still running after the stop");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn servers_run_in_the_background() {
        let (base, root) = workspace();
        for server in ["python -m http.server 8000", "python3 -m http.server", "npm run dev", "npm start", "npx serve .", "npx http-server -p 8080", "live-server", "php -S localhost:8000", "flask run", "uvicorn main:app --reload", "npx vite"] {
            let args = json!({"command": server});
            assert_eq!(Shell.prepare(&args, Some(&root)).unwrap()["background"], true, "{server}");
            assert!(Shell.title(&args).starts_with("Chạy nền: "), "the card says so: {server}");
        }
        for ok in ["python -m unittest", "npm test", "npm run build", "python app.py", "start index.html"] {
            assert_eq!(Shell.prepare(&json!({"command": ok}), Some(&root)).unwrap()["background"], false, "{ok}");
        }
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn powershell_errors_are_plain_text() {
        let clixml = "#< CLIXML\r\n<Objs Version=\"1.1.0.1\" xmlns=\"http://schemas.microsoft.com/powershell/2004/04\"><S S=\"Error\">At line:1 char:28_x000D__x000A_</S><S S=\"Error\">+ python -m http.server 8000 &amp;_x000D__x000A_</S><S S=\"Error\">The ampersand (&amp;) character is not allowed._x000D__x000A_</S></Objs>";
        let text = plain_stderr(clixml);
        assert!(text.contains("+ python -m http.server 8000 &\n") && text.contains("The ampersand (&) character is not allowed."), "{text}");
        assert!(!text.contains("<Objs") && !text.contains("_x000D_") && !text.contains("CLIXML"), "{text}");
        assert_eq!(plain_stderr("Traceback: lỗi"), "Traceback: lỗi");
    }

    #[test]
    fn endless_output_keeps_the_tail_within_cap() {
        let (base, root) = workspace();
        let out = command(&root, "python -c \"[print(f'dòng {i}') for i in range(1, 200001)]\"", secs(60), 3000).unwrap();
        assert!(out.len() <= 3500 && out.contains("dòng 200000") && out.contains("đã bỏ phần đầu"), "{} bytes", out.len());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn timeout_and_drop_kill_the_process_tree() {
        // Needs PowerShell to start well inside the 5 s timeout; a CI runner's cold PowerShell
        // takes ~25 s, so the timeout fires before the grandchild exists. Runs locally only.
        if std::env::var_os("CI").is_some() {
            return;
        }
        let (base, root) = workspace();
        // The command starts a grandchild, writes its pid, then waits.
        let tree = "$p = Start-Process powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 60' -PassThru -WindowStyle Hidden; Set-Content pid.txt $p.Id; Start-Sleep 60";
        let started = Instant::now();
        let error = command(&root, tree, secs(5), 4000).unwrap_err();
        assert!(error.contains("dừng sau 5 giây") && started.elapsed() < secs(15), "{error}");
        std::thread::sleep(Duration::from_millis(500));
        assert!(!alive(read_pid(&root)), "grandchild still running after the timeout");
        // Stop: the turn drops the running command.
        std::fs::remove_file(root.join("pid.txt")).unwrap();
        let _ = tauri::async_runtime::block_on(async { tokio::time::timeout(secs(5), run_command(&root, tree, secs(60), 4000)).await });
        std::thread::sleep(Duration::from_millis(500));
        assert!(!alive(read_pid(&root)), "grandchild still running after the stop");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn outside_paths_are_flagged_and_file_names_redirected() {
        for c in [r"Get-Content C:\Windows\win.ini", r"cd ..\other", r"type \\server\share\a", "ls ~/x", "echo $env:USERPROFILE", "cat ../secret"] {
            assert!(reaches_outside(c), "{c}");
        }
        for c in ["python -m unittest", "cargo test", "node a.js", "python calc.py", "echo a..b"] {
            assert!(!reaches_outside(c), "{c}");
        }
        let (base, root) = workspace();
        let tool = Registry::builtin().get("run_command").unwrap();
        // llama3.2:3b on 10/12 "read" calc.py with run_command "calc.py": hinted, no approval asked.
        assert!(tool.prepare(&json!({"command": "calc.py"}), Some(&root)).unwrap_err().contains("read_file"));
        assert!(tool.prepare(&json!({"command": "  "}), Some(&root)).is_err());
        let card = tool.prepare(&json!({"command": r"Get-Content C:\x.txt"}), Some(&root)).unwrap();
        assert_eq!(card["warning"], "Lệnh có đường dẫn ra ngoài thư mục dự án");
        assert_eq!(card["cwd"], root.display().to_string());
        assert!(tool.prepare(&json!({"command": "python -m unittest"}), Some(&root)).unwrap().get("warning").is_none());
        let _ = std::fs::remove_dir_all(base);
    }
}
