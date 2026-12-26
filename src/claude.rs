use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::model;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClaudeMode {
    /// Uses locally installed `claude` CLI on Ubuntu (no separate API key needed).
    ClaudeCli,
    /// Calls Anthropic Messages API directly over HTTPS using the user's API key.
    AnthropicApi,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterPrompt {
    pub id: String,
    pub name: String,
    pub instruction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaudeConfig {
    pub mode: ClaudeMode,
    pub api_key: String,
    pub model: String,
    pub prompts: Vec<MasterPrompt>,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        let mode = if find_claude_cli().is_some() {
            ClaudeMode::ClaudeCli
        } else {
            ClaudeMode::AnthropicApi
        };
        Self {
            mode,
            api_key: String::new(),
            model: "claude-sonnet-4-20250514".to_string(),
            prompts: default_master_prompts(),
        }
    }
}

pub fn default_master_prompts() -> Vec<MasterPrompt> {
    vec![
        MasterPrompt {
            id: model::new_id(),
            name: "A. Notulen & Ringkasan Rapat".into(),
            instruction: "Ubah catatan mentah berikut menjadi notulen rapat yang rapi dalam Bahasa Indonesia menggunakan Markdown:\n\
                          - Judul & Ringkasan Singkat (# dan paragraf pendek)\n\
                          - Poin Diskusi Utama (## dan daftar bullet •)\n\
                          - Keputusan Penting (##)\n\
                          - Tindak Lanjut / Action Items menggunakan format ceklis `- [ ]`.\n\
                          Jangan tambahkan basa-basi pembuka atau penutup, langsung keluarkan isi catatan hasilnya."
                .into(),
        },
        MasterPrompt {
            id: model::new_id(),
            name: "B. Laporan Terstruktur & Rapi".into(),
            instruction: "Rapikan catatan berikut menjadi dokumen terstruktur dalam Bahasa Indonesia dengan format:\n\
                          # Ringkasan Eksekutif\n\
                          ## Detail & Fakta Utama\n\
                          ## Risiko / Catatan Penting\n\
                          ## Rekomendasi Langkah Berikutnya\n\
                          Pertahankan semua fakta, angka, tanggal, dan nama asli dari catatan."
                .into(),
        },
        MasterPrompt {
            id: model::new_id(),
            name: "C. Ekstrak Daftar Tugas & Prioritas".into(),
            instruction: "Ekstrak seluruh tugas dan rencana dari catatan berikut menjadi daftar ceklis prioritas dalam Bahasa Indonesia:\n\
                          ## Prioritas Tinggi\n\
                          - [ ] ...\n\
                          ## Prioritas Menengah\n\
                          - [ ] ...\n\
                          ## Catatan Tambahan\n\
                          Gunakan format `- [ ]` untuk setiap tugas agar bisa langsung dicentang di aplikasi."
                .into(),
        },
    ]
}

/// Stored strictly in the system user data directory (`~/.local/share/catatan-notebook/ai_config.json`)
/// with owner-only `0600` permissions — NEVER inside the source code folder.
pub fn config_file_path() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("catatan-notebook").join("ai_config.json")
}

impl ClaudeConfig {
    pub fn load() -> Self {
        let path = config_file_path();
        match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_file_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Gagal membuat folder konfigurasi: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Gagal menyusun konfigurasi: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("Gagal menulis konfigurasi: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, &path).map_err(|e| format!("Gagal menyimpan konfigurasi: {e}"))?;
        Ok(())
    }
}

/// Locates the local `claude` CLI binary on Ubuntu (searching PATH, ~/.local/bin, and nvm paths
/// so it works even when launched from the Ubuntu Dock).
pub fn find_claude_cli() -> Option<PathBuf> {
    #[cfg(windows)]
    let lookup_cmd = "where";
    #[cfg(not(windows))]
    let lookup_cmd = "which";

    if let Ok(out) = Command::new(lookup_cmd).arg("claude").output() {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .find(|s| !s.is_empty() && Path::new(s).is_file())
            {
                return Some(PathBuf::from(first));
            }
        }
    }

    let home = dirs::home_dir()?;
    let direct = [
        home.join(".local/bin/claude"),
        home.join(".claude/local/claude"),
        PathBuf::from("/usr/local/bin/claude"),
    ];
    for p in direct {
        if p.is_file() {
            return Some(p);
        }
    }

    // Search ~/.nvm/versions/node/*/bin/claude (newest version first)
    let nvm_nodes = home.join(".nvm/versions/node");
    if let Ok(entries) = fs::read_dir(nvm_nodes) {
        let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        versions.sort();
        versions.reverse();
        for v in versions {
            let candidate = v.join("bin").join("claude");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Formats a single selected note using Claude according to the chosen Master Prompt.
/// Strictly opt-in: ONLY invoked when the user explicitly clicks "Generate dengan Claude".
pub fn generate_with_claude(
    cfg: &ClaudeConfig,
    master_prompt: &MasterPrompt,
    page_title: &str,
    note_body: &str,
) -> Result<String, String> {
    let user_payload = build_user_prompt(master_prompt, page_title, note_body);
    match cfg.mode {
        ClaudeMode::ClaudeCli => call_claude_cli(&user_payload),
        ClaudeMode::AnthropicApi => call_anthropic_api(cfg, master_prompt, page_title, note_body),
    }
}

pub fn build_user_prompt(master_prompt: &MasterPrompt, page_title: &str, note_body: &str) -> String {
    format!(
        "INSTRUKSI MASTER PROMPT ({}):\n{}\n\n\
         ---\n\
         JUDUL CATATAN: {}\n\
         ISI CATATAN:\n{}\n\
         ---\n\
         Keluarkan HANYA hasil catatan yang sudah diformat sesuai instruksi di atas.",
        master_prompt.name, master_prompt.instruction, page_title, note_body
    )
}

fn call_claude_cli(prompt: &str) -> Result<String, String> {
    let bin = find_claude_cli().ok_or_else(|| {
        "Claude CLI ('claude') tidak ditemukan di perangkat Anda. Pilih mode 'Anthropic API Key' atau pasang Claude CLI terlebih dahulu.".to_string()
    })?;

    let mut child = Command::new(&bin)
        .args(["-p", "--output-format", "text"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Gagal menjalankan Claude CLI: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(prompt.as_bytes())
            .map_err(|e| format!("Gagal mengirim catatan ke Claude CLI: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Gagal membaca hasil dari Claude CLI: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !err.is_empty() { err } else { out };
        return Err(format!("Claude CLI gagal: {detail}"));
    }

    let result = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if result.is_empty() {
        Err("Claude mengembalikan hasil kosong.".into())
    } else {
        Ok(result)
    }
}

fn call_anthropic_api(
    cfg: &ClaudeConfig,
    master_prompt: &MasterPrompt,
    page_title: &str,
    note_body: &str,
) -> Result<String, String> {
    let api_key = cfg.api_key.trim();
    if api_key.is_empty() {
        return Err(
            "Masukkan Anthropic API Key terlebih dahulu, atau ganti mode ke 'Claude CLI Lokal'."
                .into(),
        );
    }

    let model_name = if cfg.model.trim().is_empty() {
        "claude-sonnet-4-20250514"
    } else {
        cfg.model.trim()
    };

    let body_json = serde_json::json!({
        "model": model_name,
        "max_tokens": 4096,
        "system": master_prompt.instruction,
        "messages": [
            {
                "role": "user",
                "content": format!("Judul catatan: {page_title}\n\nIsi catatan:\n{note_body}")
            }
        ]
    })
    .to_string();

    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "90",
            "-X",
            "POST",
            "https://api.anthropic.com/v1/messages",
            "-H",
            &format!("x-api-key: {api_key}"),
            "-H",
            "anthropic-version: 2023-06-01",
            "-H",
            "content-type: application/json",
            "--data-binary",
            "@-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Gagal menjalankan curl: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(body_json.as_bytes())
            .map_err(|e| format!("Gagal mengirim permintaan API: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Gagal membaca respons API: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("Koneksi ke Anthropic API gagal: {err}"));
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("Respons API tidak valid: {e}"))?;

    if let Some(err_msg) = parsed.pointer("/error/message").and_then(|v| v.as_str()) {
        return Err(format!("Anthropic API: {err_msg}"));
    }

    let mut combined = String::new();
    if let Some(arr) = parsed.get("content").and_then(|v| v.as_array()) {
        for block in arr {
            if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(t);
                }
            }
        }
    }

    if combined.trim().is_empty() {
        Err("Claude API mengembalikan hasil kosong.".into())
    } else {
        Ok(combined.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_prompts_and_system_config_path() {
        let cfg = ClaudeConfig::default();
        assert_eq!(cfg.prompts.len(), 3);
        let p = config_file_path();
        assert!(p.to_string_lossy().contains("catatan-notebook"));
        let built = build_user_prompt(&cfg.prompts[0], "Rapat Q1", "Bahas jadwal rilis");
        assert!(built.contains("Rapat Q1"));
        assert!(built.contains("Bahas jadwal rilis"));
    }
}
