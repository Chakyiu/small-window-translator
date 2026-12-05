use anyhow::{Context, Result, bail};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
#[cfg(target_os = "macos")]
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Playback {
    child: Child,
    cleanup: Option<PathBuf>,
}

impl Playback {
    fn process(child: Child) -> Self {
        Self {
            child,
            cleanup: None,
        }
    }

    fn file(child: Child, path: PathBuf) -> Self {
        Self {
            child,
            cleanup: Some(path),
        }
    }

    fn cleanup_file(&mut self) {
        if let Some(path) = self.cleanup.take() {
            let _ = fs::remove_file(path);
        }
    }
}

static PLAYBACK: Mutex<Option<Playback>> = Mutex::new(None);

const MAX_CHARS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechMode {
    System,
    NaturalSystem,
    Youdao,
}

pub fn speak_with(text: &str, lang: &str, mode: SpeechMode) -> Result<()> {
    stop();
    let spoken = trim_speech(text);
    if spoken.is_empty() {
        bail!("Nothing to speak");
    }
    let playback = match mode {
        SpeechMode::System => spawn_speech(spoken, lang, false).map(Playback::process)?,
        SpeechMode::NaturalSystem => spawn_speech(spoken, lang, true).map(Playback::process)?,
        SpeechMode::Youdao => spawn_youdao(spoken, lang)
            .or_else(|_| spawn_speech(spoken, lang, true).map(Playback::process))?,
    };
    *PLAYBACK.lock().unwrap_or_else(|e| e.into_inner()) = Some(playback);
    Ok(())
}

pub fn stop() {
    let mut slot = PLAYBACK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut playback) = slot.take() {
        let _ = playback.child.kill();
        let _ = playback.child.wait();
        playback.cleanup_file();
    }
}

pub fn is_speaking() -> bool {
    let mut slot = PLAYBACK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(playback) = slot.as_mut() else {
        return false;
    };
    match playback.child.try_wait() {
        Ok(Some(_)) => {
            if let Some(mut playback) = slot.take() {
                playback.cleanup_file();
            }
            false
        }
        Ok(None) => true,
        Err(_) => {
            if let Some(mut playback) = slot.take() {
                playback.cleanup_file();
            }
            false
        }
    }
}

fn trim_speech(text: &str) -> &str {
    let text = text.trim();
    if text.chars().count() <= MAX_CHARS {
        return text;
    }
    let end = text.char_indices().nth(MAX_CHARS).map(|(i, _)| i).unwrap_or(text.len());
    text[..end].trim()
}

fn spawn_speech(text: &str, lang: &str, natural: bool) -> Result<Child> {
    #[cfg(not(target_os = "macos"))]
    let _ = natural;
    #[cfg(target_os = "macos")]
    {
        return spawn_macos(text, lang, natural);
    }
    #[cfg(target_os = "windows")]
    {
        return spawn_windows(text, lang);
    }
    #[cfg(target_os = "linux")]
    {
        return spawn_linux(text, lang);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (text, lang);
        bail!("Text-to-speech is not available on this OS");
    }
}

fn spawn_youdao(text: &str, lang: &str) -> Result<Playback> {
    let audio = download_youdao_audio(text, lang)?;
    if audio.len() < 128 {
        bail!("Youdao returned no pronunciation audio");
    }
    let path = write_temp_audio(&audio)?;
    match spawn_audio_file(&path) {
        Ok(child) => Ok(Playback::file(child, path)),
        Err(err) => {
            let _ = fs::remove_file(&path);
            Err(err)
        }
    }
}

fn download_youdao_audio(text: &str, lang: &str) -> Result<Vec<u8>> {
    let url = youdao_voice_url(text, lang);
    let client = reqwest::blocking::Client::builder()
        .user_agent("swtrans/0.1")
        .timeout(Duration::from_secs(5))
        .build()?;
    let response = client
        .get(url)
        .send()
        .context("Youdao pronunciation request failed")?;
    if !response.status().is_success() {
        bail!("Youdao pronunciation HTTP {}", response.status());
    }
    Ok(response.bytes()?.to_vec())
}

fn youdao_voice_url(text: &str, lang: &str) -> String {
    let mut url = format!(
        "https://dict.youdao.com/dictvoice?type=0&audio={}",
        urlencoding::encode(text)
    );
    if let Some(le) = youdao_voice_lang(lang) {
        url.push_str("&le=");
        url.push_str(le);
    }
    url
}

fn youdao_voice_lang(lang: &str) -> Option<&'static str> {
    Some(match lang {
        "en" => "en",
        "zh" | "zh-cn" | "zh-tw" => "zh",
        "ja" => "ja",
        "ko" => "ko",
        "fr" => "fr",
        "de" => "de",
        "es" => "es",
        "pt" => "pt",
        "ru" => "ru",
        "it" => "it",
        "vi" => "vi",
        "th" => "th",
        "id" => "id",
        "ar" => "ar",
        _ => return None,
    })
}

fn write_temp_audio(audio: &[u8]) -> Result<PathBuf> {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let path = std::env::temp_dir().join(format!(
        "swtrans-youdao-{}-{unique}.mp3",
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(audio)?;
    Ok(path)
}

#[cfg(target_os = "macos")]
fn spawn_audio_file(path: &Path) -> Result<Child> {
    Command::new("afplay")
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("macOS `afplay` is not available")
}

#[cfg(target_os = "windows")]
fn spawn_audio_file(path: &Path) -> Result<Child> {
    let script = "Add-Type -AssemblyName PresentationCore; \
        $p = New-Object System.Windows.Media.MediaPlayer; \
        $p.Open([Uri]$env:SWTRANS_AUDIO); \
        $deadline = [DateTime]::UtcNow.AddSeconds(10); \
        while (-not $p.NaturalDuration.HasTimeSpan) { \
            if ([DateTime]::UtcNow -gt $deadline) { exit 1 }; \
            Start-Sleep -Milliseconds 50 \
        }; \
        $p.Play(); \
        $end = [DateTime]::UtcNow.AddSeconds(15); \
        while ($p.Position -lt $p.NaturalDuration.TimeSpan -and [DateTime]::UtcNow -lt $end) { Start-Sleep -Milliseconds 100 }; \
        $p.Close()";
    Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .env("SWTRANS_AUDIO", path.as_os_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Windows PowerShell audio playback is not available")
}

#[cfg(target_os = "linux")]
fn spawn_audio_file(path: &Path) -> Result<Child> {
    let players: &[(&str, &[&str])] = &[
        ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
        ("mpg123", &["-q"]),
        ("play", &["-q"]),
    ];
    for (program, args) in players {
        if let Ok(child) = Command::new(*program)
            .args(*args)
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            return Ok(child);
        }
    }
    bail!("Install ffplay, mpg123, or sox for Youdao pronunciation audio")
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn spawn_audio_file(path: &Path) -> Result<Child> {
    let _ = path;
    bail!("Audio file playback is not available on this OS")
}

#[cfg(target_os = "macos")]
fn spawn_macos(text: &str, lang: &str, natural: bool) -> Result<Child> {
    let mut cmd = Command::new("say");
    if let Some(voice) = macos_voice_for(lang, natural) {
        cmd.arg("-v").arg(voice);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("macOS `say` is not available")?;
    write_stdin(&mut child, text)?;
    Ok(child)
}

#[cfg(target_os = "macos")]
fn macos_voice_for(lang: &str, natural: bool) -> Option<String> {
    choose_macos_voice(macos_voices(), lang, natural)
}

const MACOS_NEURAL_VOICES: &[&str] = &["Reed", "Shelley", "Sandy", "Flo", "Rocko", "Eddy"];

fn choose_macos_voice(voices: &[Voice], lang: &str, natural: bool) -> Option<String> {
    let wanted = locale_prefix(lang)?;
    let matches = |voice: &Voice| {
        voice.locale.starts_with(&wanted)
            || (wanted.ends_with('_') && voice.locale.starts_with(wanted.trim_end_matches('_')))
    };
    if natural {
        for preferred in MACOS_NEURAL_VOICES {
            if let Some(voice) = voices.iter().find(|voice| {
                matches(voice)
                    && voice
                        .name
                        .strip_prefix(preferred)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(" ("))
            }) {
                return Some(voice.name.clone());
            }
        }
    }
    voices
        .iter()
        .find(|voice| matches(voice))
        .map(|voice| voice.name.clone())
}

#[derive(Debug, Clone)]
struct Voice {
    name: String,
    locale: String,
}

#[cfg(target_os = "macos")]
fn macos_voices() -> &'static [Voice] {
    static VOICES: OnceLock<Vec<Voice>> = OnceLock::new();
    VOICES.get_or_init(|| {
        let output = Command::new("say").args(["-v", "?"]).output().ok();
        let raw = output
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default();
        parse_say_voices(&raw)
    })
}

fn parse_say_voices(raw: &str) -> Vec<Voice> {
    raw.lines().filter_map(parse_say_voice_line).collect()
}

/// Parses one line from `say -v ?`. Apple uses both legacy (`Albert en_US`) and
/// labeled names (`Eddy (Chinese (Taiwan)) zh_TW`); locale is always a `xx_XX` token.
fn parse_say_voice_line(line: &str) -> Option<Voice> {
    let line = line.split('#').next()?.trim();
    if line.is_empty() {
        return None;
    }
    for (idx, word) in line.split_whitespace().enumerate() {
        if !is_say_locale_token(word) {
            continue;
        }
        let name = line
            .split_whitespace()
            .take(idx)
            .collect::<Vec<_>>()
            .join(" ");
        if name.is_empty() {
            return None;
        }
        return Some(Voice {
            name,
            locale: word.to_string(),
        });
    }
    None
}

fn is_say_locale_token(token: &str) -> bool {
    let Some((lang, region)) = token.split_once('_') else {
        return false;
    };
    lang.len() == 2
        && lang.chars().all(|c| c.is_ascii_lowercase())
        && !region.is_empty()
        && region.chars().all(|c| c.is_ascii_alphabetic())
}

fn locale_prefix(lang: &str) -> Option<String> {
    Some(
        match lang {
            "en" => "en_",
            "zh" => "zh_CN",
            "zh-tw" => "zh_TW",
            "ja" => "ja_",
            "ko" => "ko_",
            "fr" => "fr_",
            "de" => "de_",
            "es" => "es_",
            "pt" => "pt_",
            "ru" => "ru_",
            "it" => "it_",
            "vi" => "vi_",
            "th" => "th_",
            "id" => "id_",
            "ar" => "ar_",
            _ => return None,
        }
        .to_string(),
    )
}

#[cfg(target_os = "windows")]
fn spawn_windows(text: &str, lang: &str) -> Result<Child> {
    let culture = windows_culture(lang);
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         try {{ $s.SelectVoiceByHints('NotSet','NotSet',0,[Globalization.CultureInfo]::GetCultureInfo('{culture}')) }} catch {{}}; \
         $s.Speak([Console]::In.ReadToEnd())"
    );
    let mut child = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Windows PowerShell TTS is not available")?;
    write_stdin(&mut child, text)?;
    Ok(child)
}

#[cfg(target_os = "windows")]
fn windows_culture(lang: &str) -> &'static str {
    match lang {
        "en" => "en-US",
        "zh" => "zh-CN",
        "zh-tw" => "zh-TW",
        "ja" => "ja-JP",
        "ko" => "ko-KR",
        "fr" => "fr-FR",
        "de" => "de-DE",
        "es" => "es-ES",
        "pt" => "pt-BR",
        "ru" => "ru-RU",
        "it" => "it-IT",
        "vi" => "vi-VN",
        "th" => "th-TH",
        "id" => "id-ID",
        "ar" => "ar-SA",
        _ => "en-US",
    }
}

#[cfg(target_os = "linux")]
fn spawn_linux(text: &str, lang: &str) -> Result<Child> {
    let voice = linux_voice(lang);
    if let Ok(mut child) = Command::new("espeak-ng")
        .args(["-v", voice])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        write_stdin(&mut child, text)?;
        return Ok(child);
    }
    if let Ok(mut child) = Command::new("espeak")
        .args(["-v", voice])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        write_stdin(&mut child, text)?;
        return Ok(child);
    }
    let mut child = Command::new("spd-say")
        .args(["-w", "-t", "female1"])
        .arg(text)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Install espeak-ng or speech-dispatcher for text-to-speech")?;
    let _ = &mut child;
    Ok(child)
}

#[cfg(target_os = "linux")]
fn linux_voice(lang: &str) -> &'static str {
    match lang {
        "zh" | "zh-tw" => "zh",
        "ja" => "ja",
        "ko" => "ko",
        "fr" => "fr",
        "de" => "de",
        "es" => "es",
        "pt" => "pt",
        "ru" => "ru",
        "it" => "it",
        "vi" => "vi",
        "th" => "th",
        "id" => "id",
        "ar" => "ar",
        _ => "en",
    }
}

fn write_stdin(child: &mut Child, text: &str) -> Result<()> {
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_say_voice_list() {
        let raw = "\
Alex                en_US    # Most people recognize me by my voice.
Tingting            zh_CN    # ...
Sinji               zh_TW    # ...
Kyoko               ja_JP    # ...
Eddy (Chinese (Taiwan)) zh_TW    # 你好，我叫Eddy。
Daniel (English (UK)) en_GB    # Hello! My name is Daniel.
";
        let voices = parse_say_voices(raw);
        assert_eq!(voices[0].name, "Alex");
        assert_eq!(voices[1].locale, "zh_CN");
        assert_eq!(voices[2].locale, "zh_TW");
        assert_eq!(voices[4].name, "Eddy (Chinese (Taiwan))");
        assert_eq!(voices[4].locale, "zh_TW");
        assert_eq!(voices[5].name, "Daniel (English (UK))");
        assert_eq!(voices[5].locale, "en_GB");
    }

    #[test]
    fn say_locale_tokens() {
        assert!(is_say_locale_token("en_US"));
        assert!(is_say_locale_token("zh_TW"));
        assert!(!is_say_locale_token("(English"));
        assert!(!is_say_locale_token("UK)"));
    }

    #[test]
    fn locale_prefixes() {
        assert_eq!(locale_prefix("zh").as_deref(), Some("zh_CN"));
        assert_eq!(locale_prefix("zh-tw").as_deref(), Some("zh_TW"));
        assert_eq!(locale_prefix("en").as_deref(), Some("en_"));
        assert_eq!(locale_prefix("auto"), None);
    }

    #[test]
    fn youdao_voice_url_encodes_word_and_language() {
        assert_eq!(
            youdao_voice_url("hello", "en"),
            "https://dict.youdao.com/dictvoice?type=0&audio=hello&le=en"
        );
        assert_eq!(
            youdao_voice_url("你好", "zh"),
            "https://dict.youdao.com/dictvoice?type=0&audio=%E4%BD%A0%E5%A5%BD&le=zh"
        );
    }

    #[test]
    fn natural_macos_voice_prefers_newer_neural_voices() {
        let raw = "\
Albert              en_US    # legacy
Reed (English (US)) en_US    # neural
Tingting            zh_CN    # legacy
Reed (Chinese (China mainland)) zh_CN    # neural
";
        let voices = parse_say_voices(raw);
        assert_eq!(
            choose_macos_voice(&voices, "en", true).as_deref(),
            Some("Reed (English (US))")
        );
        assert_eq!(
            choose_macos_voice(&voices, "zh", true).as_deref(),
            Some("Reed (Chinese (China mainland))")
        );
        assert_eq!(
            choose_macos_voice(&voices, "en", false).as_deref(),
            Some("Albert")
        );
    }

    #[test]
    fn natural_macos_voice_falls_back_to_installed_voice() {
        let voices = parse_say_voices("Alex en_US    # legacy\n");
        assert_eq!(
            choose_macos_voice(&voices, "en", true).as_deref(),
            Some("Alex")
        );
    }

    #[test]
    fn trims_long_speech() {
        let long = "ab".repeat(2000);
        assert!(trim_speech(&long).chars().count() <= MAX_CHARS);
        assert_eq!(trim_speech("  hi  "), "hi");
    }
}
