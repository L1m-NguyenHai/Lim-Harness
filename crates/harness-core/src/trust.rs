//! Text that comes with a project (`rules`, and the skills and agents in harness-plugins):
//! somebody else may have written it, so nothing of it takes effect until the person has allowed
//! exactly that text for that folder. The choice is kept with a hash of the text, and changed
//! text is asked about again.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Longer files are refused: nobody would read them before allowing them.
pub const MAX_FILE: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Never decided for this folder.
    #[default]
    New,
    /// Allowed before, but the text is different now.
    Changed,
    Allowed,
    /// The person said no; stays so when the text changes.
    Refused,
}

#[derive(Clone, Serialize, Deserialize)]
struct Choice {
    digest: String,
    allowed: bool,
}

/// The file's content: folder → choice.
#[derive(Default, Serialize, Deserialize)]
struct Choices {
    #[serde(default)]
    folders: BTreeMap<String, Choice>,
}

static WRITE: Mutex<()> = Mutex::new(());

fn key(root: &Path) -> String {
    root.to_string_lossy().trim_start_matches(r"\\?\").to_string()
}

/// One file of choices, shared by the app and the CLI.
pub struct Trust(pub PathBuf);

impl Trust {
    pub fn named(file: &str) -> Self {
        Self(harness_privacy::network::dir().join(file))
    }

    fn choices(&self) -> Choices {
        fs::read(&self.0).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    /// What the person decided for the text with this `digest`.
    pub fn state(&self, root: &Path, digest: &str) -> State {
        match self.choices().folders.get(&key(root)) {
            None => State::New,
            Some(choice) if !choice.allowed => State::Refused,
            Some(choice) if choice.digest == digest => State::Allowed,
            Some(_) => State::Changed,
        }
    }

    pub fn save(&self, root: &Path, digest: &str, allowed: bool) -> Result<(), String> {
        let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.choices();
        all.folders.insert(key(root), Choice { digest: digest.to_string(), allowed });
        let failed = |e: std::io::Error| format!("Không lưu được lựa chọn: {e}");
        if let Some(dir) = self.0.parent() {
            fs::create_dir_all(dir).map_err(failed)?;
        }
        let temp = self.0.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
        fs::write(&temp, serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?).map_err(failed)?;
        fs::rename(&temp, &self.0).map_err(failed)
    }
}

pub fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Characters that do not show on screen could hide instructions from the person allowing them.
fn visible(c: char) -> bool {
    !(c.is_control() && !matches!(c, '\n' | '\t'))
        && !matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
}

/// `text` without the characters that do not show on screen.
pub fn clean(text: &str) -> String {
    text.chars().filter(|c| visible(*c)).collect()
}

/// The visible text of `name` (a path inside `root`); None when it is missing or empty. Same
/// checks as the read tools: inside the folder, not through a link.
pub fn read_text(root: &Path, name: &str) -> Result<Option<String>, String> {
    match fs::symlink_metadata(root.join(name)) {
        Err(_) => return Ok(None),
        Ok(meta) if meta.is_dir() => return Ok(None),
        Ok(_) => {}
    }
    let path = crate::workspace::workspace_path(root, "read_file", name)?;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|_| format!("Không đọc được {name}."))?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(format!("{name} dài quá 64 KB nên không được dùng."));
    }
    let raw = String::from_utf8(bytes).map_err(|_| format!("{name} không phải văn bản UTF-8 nên không được dùng."))?;
    let text = clean(&raw).trim().to_string();
    Ok((!text.is_empty()).then_some(text))
}
