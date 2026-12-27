use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_IPC_PORT: u16 = 18765;
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+D";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub source_lang: String,
    pub target_lang: String,
    pub ipc_port: u16,
    pub start_at_login: bool,
    pub show_in_menu_bar: bool,
    pub deepl: DeepLConfig,
    pub openai: OpenAiConfig,
    pub libre: LibreConfig,
    pub google: GoogleConfig,
    pub youdao: YoudaoConfig,
    pub apple: AppleConfig,
    pub ai: AiConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_HOTKEY.to_string(),
            source_lang: "auto".to_string(),
            target_lang: "zh".to_string(),
            ipc_port: DEFAULT_IPC_PORT,
            start_at_login: false,
            show_in_menu_bar: true,
            deepl: DeepLConfig::default(),
            openai: OpenAiConfig::default(),
            libre: LibreConfig::default(),
            google: GoogleConfig::default(),
            youdao: YoudaoConfig::default(),
            apple: AppleConfig::default(),
            ai: AiConfig::default(),
        }
    }
}

pub const DEFAULT_AI_PROMPT: &str = "Translate the following text from {source_label} to {target_label}.\nReturn only the translated text. Do not add commentary, labels, quotes, or markdown.\n\n{text}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    #[default]
    Openai,
    Gemini,
    Anthropic,
    OpenaiCompatible,
}

impl AiProvider {
    pub fn settings_label(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI",
            Self::Gemini => "Gemini",
            Self::Anthropic => "Anthropic",
            Self::OpenaiCompatible => "OpenAI-compatible",
        }
    }

    pub fn card_title(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI",
            Self::Gemini => "Gemini",
            Self::Anthropic => "Anthropic",
            Self::OpenaiCompatible => "AI",
        }
    }

    pub fn key_placeholder(self) -> &'static str {
        match self {
            Self::Openai => "sk-…",
            Self::Gemini => "AIza…",
            Self::Anthropic => "sk-ant-…",
            Self::OpenaiCompatible => "optional for local servers",
        }
    }

    pub fn key_required(self) -> bool {
        !matches!(self, Self::OpenaiCompatible)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiProviderConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub enabled: bool,
    pub provider: AiProvider,
    pub allow_thinking: bool,
    pub prompt: String,
    pub openai: AiProviderConfig,
    pub gemini: AiProviderConfig,
    pub anthropic: AiProviderConfig,
    pub openai_compatible: AiProviderConfig,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: AiProvider::Openai,
            allow_thinking: false,
            prompt: DEFAULT_AI_PROMPT.to_string(),
            openai: AiProviderConfig {
                api_key: String::new(),
                base_url: "https://api.openai.com/v1".to_string(),
                model: "gpt-6-luna".to_string(),
            },
            gemini: AiProviderConfig {
                api_key: String::new(),
                base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
                model: "gemini-3.5-flash-lite".to_string(),
            },
            anthropic: AiProviderConfig {
                api_key: String::new(),
                base_url: "https://api.anthropic.com".to_string(),
                model: "claude-haiku-5-5".to_string(),
            },
            openai_compatible: AiProviderConfig::default(),
        }
    }
}

impl AiConfig {
    pub fn selected(&self) -> &AiProviderConfig {
        match self.provider {
            AiProvider::Openai => &self.openai,
            AiProvider::Gemini => &self.gemini,
            AiProvider::Anthropic => &self.anthropic,
            AiProvider::OpenaiCompatible => &self.openai_compatible,
        }
    }

    pub fn selected_mut(&mut self) -> &mut AiProviderConfig {
        match self.provider {
            AiProvider::Openai => &mut self.openai,
            AiProvider::Gemini => &mut self.gemini,
            AiProvider::Anthropic => &mut self.anthropic,
            AiProvider::OpenaiCompatible => &mut self.openai_compatible,
        }
    }

    pub fn is_ready(&self) -> bool {
        let creds = self.selected();
        let key_ok = !self.provider.key_required() || !creds.api_key.trim().is_empty();
        key_ok && !creds.base_url.trim().is_empty() && !creds.model.trim().is_empty()
    }

    pub fn not_ready_error(&self) -> String {
        let creds = self.selected();
        let name = self.provider.card_title();
        if self.provider.key_required() && creds.api_key.trim().is_empty() {
            format!("Add a {name} API key in Settings → AI.")
        } else if creds.base_url.trim().is_empty() {
            "Add a Base URL in Settings → AI.".to_string()
        } else {
            "Add a model name in Settings → AI.".to_string()
        }
    }

    pub fn missing_setup_warning(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let creds = self.selected();
        let label = self.provider.settings_label();
        if self.provider.key_required() && creds.api_key.trim().is_empty() {
            Some(format!(
                "AI translation is on, but the {label} API key is empty. The AI card will show an error until you add a key. Other translators still run."
            ))
        } else if creds.base_url.trim().is_empty() {
            Some(
                "AI translation is on, but the Base URL is empty. The AI card will show an error until you add a Base URL. Other translators still run."
                    .to_string(),
            )
        } else if creds.model.trim().is_empty() {
            Some(
                "AI translation is on, but the model is empty. The AI card will show an error until you add a model. Other translators still run."
                    .to_string(),
            )
        } else {
            None
        }
    }

    pub fn skip_legacy_openai_translate(&self) -> bool {
        self.enabled
            && self.is_ready()
            && matches!(
                self.provider,
                AiProvider::Openai | AiProvider::OpenaiCompatible
            )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DeepLConfig {
    pub enabled: bool,
    pub api_key: String,
    pub use_pro: bool,
}

impl Default for DeepLConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            api_key: String::new(),
            use_pro: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiConfig {
    pub enabled: bool,
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    pub whisper_model: String,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            api_key: String::new(),
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
            whisper_model: "whisper-1".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LibreConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub api_key: String,
}

impl Default for LibreConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            endpoint: String::new(),
            api_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GoogleConfig {
    /// Unofficial no-key endpoint. Default off: ToS and breakage risk.
    pub enabled: bool,
}

impl Default for GoogleConfig {
    fn default() -> Self {
        Self { enabled: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct YoudaoConfig {
    /// Unofficial dict.youdao.com lookup. Default on: no key required.
    pub enabled: bool,
}

impl Default for YoudaoConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppleConfig {
    /// macOS Dictionary Services. Ignored on other platforms.
    pub enabled: bool,
}

impl Default for AppleConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Config {
    pub fn config_path() -> Result<PathBuf> {
        let dirs = directories::ProjectDirs::from("dev", "swtrans", "swtrans")
            .context("could not resolve config directory")?;
        Ok(dirs.config_dir().join("config.toml"))
    }

    fn legacy_config_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("dev", "sw-dict", "sw-dict")
            .map(|dirs| dirs.config_dir().join("config.toml"))
    }

    pub fn load() -> Self {
        if let Ok(path) = Self::config_path() {
            if path.exists() {
                return Self::load_from(&path).unwrap_or_default();
            }
        }
        if let Some(legacy) = Self::legacy_config_path() {
            if let Ok(cfg) = Self::load_from(&legacy) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn has_saved_file() -> bool {
        Self::config_path().map(|p| p.exists()).unwrap_or(false)
            || Self::legacy_config_path().is_some_and(|p| p.exists())
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)?;
        let cfg: Config = toml::from_str(&raw)?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = Self::config_path()?;
        self.save_to(&path)?;
        Ok(path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self)?;
        fs::write(path, raw)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn round_trip_toml() {
        let dir = env::temp_dir().join(format!(
            "swtrans-cfg-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.target_lang = "ja".into();
        cfg.deepl.api_key = "secret".into();
        cfg.show_in_menu_bar = false;
        cfg.save_to(&path).unwrap();
        let loaded = Config::load_from(&path).unwrap();
        assert_eq!(loaded.target_lang, "ja");
        assert_eq!(loaded.deepl.api_key, "secret");
        assert!(!loaded.google.enabled);
        assert!(loaded.youdao.enabled);
        assert!(loaded.apple.enabled);
        assert!(!loaded.show_in_menu_bar);
        assert!(!loaded.ai.enabled);
        assert_eq!(loaded.ai.provider, AiProvider::Openai);
        assert!(!loaded.ai.allow_thinking);
        assert_eq!(loaded.ai.openai.model, "gpt-6-luna");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_menu_bar_preference_defaults_visible() {
        let cfg: Config = toml::from_str("").unwrap();
        assert!(cfg.show_in_menu_bar);
    }

    #[test]
    fn missing_ai_block_defaults_off() {
        let cfg: Config = toml::from_str("[openai]\nenabled = true\n").unwrap();
        assert!(!cfg.ai.enabled);
        assert_eq!(cfg.ai.prompt, DEFAULT_AI_PROMPT);
        assert_eq!(cfg.ai.gemini.model, "gemini-3.5-flash-lite");
        assert_eq!(cfg.ai.anthropic.model, "claude-haiku-5-5");
        assert!(cfg.ai.openai_compatible.base_url.is_empty());
        assert!(cfg.openai.enabled);
    }

    #[test]
    fn ai_credentials_round_trip_per_provider() {
        let dir = env::temp_dir().join(format!(
            "swtrans-ai-cfg-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.ai.enabled = true;
        cfg.ai.provider = AiProvider::Gemini;
        cfg.ai.openai.api_key = "openai-secret".into();
        cfg.ai.gemini.api_key = "gemini-secret".into();
        cfg.ai.prompt = "Custom {text}".into();
        cfg.save_to(&path).unwrap();
        let loaded = Config::load_from(&path).unwrap();
        assert!(loaded.ai.enabled);
        assert_eq!(loaded.ai.provider, AiProvider::Gemini);
        assert_eq!(loaded.ai.openai.api_key, "openai-secret");
        assert_eq!(loaded.ai.gemini.api_key, "gemini-secret");
        assert_eq!(loaded.ai.prompt, "Custom {text}");
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("[ai]"));
        assert!(raw.contains("[ai.openai]"));
        let _ = fs::remove_dir_all(dir);
    }
}
