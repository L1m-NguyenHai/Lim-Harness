use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

const TIMEOUT: Duration = Duration::from_secs(120);
const OUTPUT_LIMIT: usize = 32 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub name: String,
    pub executable: PathBuf,
    pub args: Vec<String>,
}

impl Task {
    pub fn new(name: &str, executable: &str, args: Vec<String>) -> Result<Self, String> {
        let executable = Path::new(executable);
        validate(name, executable, &args)?;
        let executable = executable
            .canonicalize()
            .map_err(|error| format!("Không mở được executable: {error}"))?;
        validate(name, &executable, &args)?;
        if !executable.is_file() {
            return Err("Executable phải là một tệp .exe.".into());
        }
        Ok(Self {
            name: name.to_owned(),
            executable,
            args,
        })
    }

    pub fn detail(&self, root: &Path) -> String {
        let args = serde_json::to_string(&self.args).unwrap_or_default();
        format!(
            "Thư mục chạy: {}\nExecutable: {}\nĐối số: {}\nGiới hạn: {} giây",
            root.display(),
            self.executable.display(),
            args,
            TIMEOUT.as_secs(),
        )
    }
}

fn validate(name: &str, executable: &Path, args: &[String]) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Tên tác vụ dùng tối đa 64 ký tự chữ, số, gạch ngang và gạch dưới.".into());
    }
    if !executable.is_absolute()
        || !executable
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        return Err("Cần đường dẫn tuyệt đối đến tệp .exe.".into());
    }
    let stem = executable
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        stem.as_str(),
        "cmd"
            | "powershell"
            | "pwsh"
            | "powershell_ise"
            | "bash"
            | "sh"
            | "zsh"
            | "wsl"
            | "cscript"
            | "wscript"
            | "mshta"
    ) {
        return Err("Đăng ký executable test hoặc build trực tiếp. CLI không nhận trình thông dịch shell làm tác vụ.".into());
    }
    if args.len() > 128
        || args.iter().any(|argument| argument.contains('\0'))
        || args.iter().map(String::len).sum::<usize>() > 16 * 1024
    {
        return Err("Đối số tác vụ quá dài hoặc có ký tự không hợp lệ.".into());
    }
    Ok(())
}

pub async fn run(task: &Task, root: &Path) -> Result<String, String> {
    run_with_timeout(task, root, TIMEOUT).await
}

async fn run_with_timeout(task: &Task, root: &Path, timeout: Duration) -> Result<String, String> {
    validate(&task.name, &task.executable, &task.args)?;
    let current = task
        .executable
        .canonicalize()
        .map_err(|error| format!("Executable không còn truy cập được: {error}"))?;
    if current != task.executable || !current.is_file() {
        return Err("Đường dẫn executable đã đổi. Hãy đăng ký lại tác vụ.".into());
    }
    let mut command = Command::new(&task.executable);
    command
        .args(&task.args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    #[cfg(windows)]
    let job = Job::new().map_err(spawn_error)?;
    let mut child = command.spawn().map_err(spawn_error)?;
    #[cfg(windows)]
    if let Err(error) = job.attach(&child) {
        if child.try_wait().map_err(spawn_error)?.is_none() {
            return Err(format!("Không gắn được tác vụ vào Windows Job: {error}"));
        }
    }
    let stdout = child
        .stdout
        .take()
        .ok_or("Không mở được stdout của tác vụ.")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Không mở được stderr của tác vụ.")?;

    let result = tokio::time::timeout(timeout, async {
        let wait = async {
            let status = child.wait().await;
            #[cfg(windows)]
            drop(job);
            status
        };
        tokio::try_join!(wait, output_tail(stdout), output_tail(stderr))
    })
    .await
    .map_err(|_| {
        format!(
            "Tác vụ quá thời gian {} giây và đã bị dừng.",
            timeout.as_secs()
        )
    })?
    .map_err(|error| format!("Không lấy được kết quả tác vụ: {error}"))?;
    let (status, stdout, stderr) = result;
    Ok(format!(
        "Mã thoát: {}\n\nstdout\n{}\n\nstderr\n{}",
        status
            .code()
            .map_or_else(|| status.to_string(), |code| code.to_string()),
        stdout,
        stderr
    ))
}

fn spawn_error(error: io::Error) -> String {
    format!("Không khởi chạy được tác vụ: {error}")
}

async fn output_tail(mut reader: impl AsyncRead + Unpin) -> io::Result<String> {
    let mut buffer = [0; 4096];
    let mut output = VecDeque::new();
    let mut truncated = false;
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let overflow = (output.len() + count).saturating_sub(OUTPUT_LIMIT);
        if overflow > 0 {
            output.drain(..overflow);
            truncated = true;
        }
        output.extend(&buffer[..count]);
    }
    let mut text = if truncated {
        "⟪Đã cắt bớt phần đầu⟫\n".to_owned()
    } else {
        String::new()
    };
    text.extend(
        String::from_utf8_lossy(output.make_contiguous())
            .chars()
            .map(|ch| {
                if ch.is_control() && !matches!(ch, '\t' | '\r' | '\n') {
                    '�'
                } else {
                    ch
                }
            }),
    );
    Ok(text)
}

#[cfg(windows)]
struct Job(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Job {
    fn new() -> io::Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // The OS terminates member processes when the last job handle closes, including on drop.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let handle = std::os::windows::io::OwnedHandle::from_raw_handle(handle);
            let mut policy = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            policy.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&policy as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&policy) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(handle))
        }
    }

    fn attach(&self, process: &tokio::process::Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        let process = process
            .raw_handle()
            .ok_or_else(|| io::Error::other("Không có handle của tác vụ."))?;
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn caps_output_at_tail_and_strips_control_characters() {
        let mut input = vec![b'A'; OUTPUT_LIMIT + 500];
        let tail = b"\x1btest failed\n";
        input.extend_from_slice(tail);
        let output = output_tail(input.as_slice()).await.unwrap();
        assert!(output.starts_with("⟪Đã cắt bớt phần đầu⟫"));
        assert!(output.ends_with("�test failed\n"));
        assert!(!output.contains('\x1b'));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn executes_registered_binary_without_a_shell() {
        let root = std::env::current_dir().unwrap();
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/where.exe");
        let task = Task::new(
            "inspect-path",
            exe.to_str().unwrap(),
            vec!["where.exe".into()],
        )
        .unwrap();
        assert!(task.detail(&root).contains(r#"["where.exe"]"#));
        assert!(run(&task, &root).await.unwrap().contains("Mã thoát: 0"));
        let cmd = exe.with_file_name("cmd.exe");
        assert!(Task::new("shell", cmd.to_str().unwrap(), vec![]).is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Child process fixture for the timeout test"]
    fn slow_task_fixture() {
        std::thread::sleep(Duration::from_secs(5));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn stops_a_task_when_its_deadline_expires() {
        let root = std::env::current_dir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let task = Task::new(
            "slow-check",
            exe.to_str().unwrap(),
            vec![
                "--exact".into(),
                "tasks::tests::slow_task_fixture".into(),
                "--ignored".into(),
            ],
        )
        .unwrap();
        let error = run_with_timeout(&task, &root, Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(error.contains("quá thời gian 1 giây"), "{error}");
    }
}
