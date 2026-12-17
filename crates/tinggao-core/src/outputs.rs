//! 输入/输出路径解析与导出写入。MCP 调用方直接传入路径；文件访问权限由调用方负责。

use crate::constants::MAX_EXPORT_BYTES;
use crate::queue::{FlashChunk, TaskDetail};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const NEED_CWD: &str = "相对路径需要客户端提供有效工作目录，或请传入绝对路径";
const BAD_INPUT: &str = "输入文件不存在或不是普通文件";
const BAD_DIR: &str = "输出目录不可用";
const WRITE_ERROR: &str = "无法保存导出文件，请检查目录权限和可用空间";

fn string(path: &Path) -> Result<String, String> {
    path.to_str().map(str::to_owned).ok_or_else(|| "路径不是有效的 UTF-8 文本".into())
}

fn resolve_path(cwd: &str, raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() {
        return Err("路径不能为空".into());
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        return Ok(path);
    }
    if cwd.is_empty() {
        return Err(NEED_CWD.into());
    }
    Ok(PathBuf::from(cwd).join(path))
}

fn clean_base(name: &str) -> String {
    let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let cleaned: String = stem
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() { "转写结果".into() } else { trimmed.to_owned() }
}

pub fn resolve_directory(cwd: &str, raw: &str) -> Result<String, String> {
    string(&resolve_path(cwd, raw)?)
}

/// 解析输入与输出目录，返回规范化字符串；不做工作区或路径安全校验，也不创建目录。
pub fn prepare(
    cwd: &str,
    path: &str,
    output_dir: Option<&str>,
) -> Result<(String, String), String> {
    let input = resolve_path(cwd, path)?;
    if !input.is_file() {
        return Err(BAD_INPUT.into());
    }
    let output = match output_dir.filter(|s| !s.is_empty()) {
        Some(raw) => resolve_path(cwd, raw)?,
        None => input
            .parent()
            .ok_or("输入路径缺少父目录")?
            .join(clean_base(path)),
    };
    if output.exists() && !output.is_dir() {
        return Err(BAD_DIR.into());
    }
    Ok((string(&input)?, string(&output)?))
}

pub fn open(record: &TaskDetail) -> Result<(), String> {
    let raw = record
        .output_dir
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or("记录没有输出目录")?;
    if !Path::new(raw).is_dir() {
        return Err("输出目录不存在或不是文件夹".into());
    }
    win::show_folder(raw)
}

fn append_speaker_part(
    out: &mut String,
    remaining: &mut &str,
    text: &str,
    speaker_id: Option<u64>,
    previous: &mut Option<Option<u64>>,
    chunk: &FlashChunk,
    labelled: &mut bool,
) -> bool {
    if text.is_empty() { return true; }
    let Some((prefix, tail)) = remaining.split_once(text) else { return false; };
    out.push_str(prefix);
    *remaining = tail;
    if *previous != Some(speaker_id) {
        if !out.is_empty() { out.push('\n'); }
        if let Some(speaker_id) = speaker_id {
            *labelled = true;
            out.push_str(&format!("[分片 {} · {}–{} ms · 说话人 {}] ", chunk.index, chunk.start_ms, chunk.end_ms, speaker_id));
        }
        *previous = Some(speaker_id);
    }
    out.push_str(text);
    true
}

fn speaker_text(record: &TaskDetail) -> Option<String> {
    let mut out = String::new();
    let mut labelled = false;
    let mut remaining = record.text.as_deref()?;
    for chunk in &record.chunks {
        let mut previous = None;
        for sentence in &chunk.sentences {
            if sentence.words.iter().any(|word| word.speaker_id.is_some()) {
                for word in &sentence.words {
                    if !append_speaker_part(&mut out, &mut remaining, &word.text,
                        word.speaker_id.or(sentence.speaker_id), &mut previous, chunk, &mut labelled) {
                        return None;
                    }
                }
            } else if !append_speaker_part(&mut out, &mut remaining, &sentence.text,
                sentence.speaker_id, &mut previous, chunk, &mut labelled) {
                return None;
            }
        }
    }
    out.push_str(remaining);
    labelled.then_some(out)
}

const FORMAT_ERROR: &str = "仅支持 txt（原文）、md（规整稿 Markdown）或 polished_txt（规整稿 TXT）导出，不生成 json/meta";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    /// 转写原文 TXT（可带说话人分片标注）。
    Text,
    /// 规整稿 Markdown（原样写入 polished_text）。
    PolishedMarkdown,
    /// 规整稿 TXT（原样写入 polished_text）。
    PolishedText,
}

impl Format {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "txt" => Ok(Self::Text),
            "md" => Ok(Self::PolishedMarkdown),
            "polished_txt" => Ok(Self::PolishedText),
            _ => Err(FORMAT_ERROR.into()),
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Text => "",
            Self::PolishedMarkdown | Self::PolishedText => "_规整",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Text | Self::PolishedText => "txt",
            Self::PolishedMarkdown => "md",
        }
    }
}

struct Payload {
    suffix: &'static str,
    extension: &'static str,
    bytes: Vec<u8>,
}

fn parse_formats(formats: &[String]) -> Result<Vec<Format>, String> {
    if formats.is_empty() {
        return Err("请选择导出格式".into());
    }
    if formats.len() > 3 {
        return Err(FORMAT_ERROR.into());
    }
    let mut parsed = Vec::with_capacity(formats.len());
    for raw in formats {
        let format = Format::parse(raw)?;
        if parsed.contains(&format) {
            return Err("导出格式重复".into());
        }
        parsed.push(format);
    }
    Ok(parsed)
}

/// 生成所选格式的全部内容；任何格式缺失或超限都在写入文件前失败。
fn render(record: &TaskDetail, formats: &[Format], speakers: bool) -> Result<Vec<Payload>, String> {
    let mut payloads = Vec::with_capacity(formats.len());
    for &format in formats {
        let (label, bytes) = match format {
            Format::Text => {
                let text = record.text.as_deref().unwrap_or_default();
                let labelled = speakers.then(|| speaker_text(record)).flatten();
                let plain = labelled.as_deref().unwrap_or(text);
                ("暂无可导出的内容", plain.as_bytes().to_vec())
            }
            Format::PolishedMarkdown | Format::PolishedText => {
                let polished = record.polished_text.as_deref().unwrap_or_default();
                if polished.trim().is_empty() {
                    return Err("该记录暂无规整结果，请先执行规整".into());
                }
                ("暂无可导出的规整结果", polished.as_bytes().to_vec())
            }
        };
        if bytes.is_empty() {
            return Err(label.into());
        }
        if bytes.len() > MAX_EXPORT_BYTES {
            return Err("导出内容超过大小上限".into());
        }
        payloads.push(Payload {
            suffix: format.suffix(),
            extension: format.extension(),
            bytes,
        });
    }
    Ok(payloads)
}

fn target_dir<'a>(record: &'a TaskDetail, output_dir: Option<&'a str>) -> Result<&'a str, String> {
    output_dir
        .filter(|s| !s.is_empty())
        .or(record.output_dir.as_deref().filter(|s| !s.is_empty()))
        .ok_or_else(|| "记录没有输出目录，请传入 output_dir".to_string())
}

fn truncate_utf16(text: &str, max_units: usize) -> &str {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        let width = ch.len_utf16();
        if units + width > max_units {
            return &text[..index];
        }
        units += width;
    }
    text
}

fn cleanup(paths: &[String]) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

pub fn export_formats(
    record: &TaskDetail,
    formats: &[String],
    speakers: bool,
    output_dir: Option<&str>,
) -> Result<Vec<String>, String> {
    let formats = parse_formats(formats)?;
    let payloads = render(record, &formats, speakers)?;
    let raw = target_dir(record, output_dir)?;
    save(record, &payloads, Path::new(raw))
}

/// MCP 自动导出等旧调用路径：仅导出原文 TXT（可带说话人分片标注），不生成 JSON/meta/Markdown。
pub fn export(
    record: &TaskDetail,
    speakers: bool,
    output_dir: Option<&str>,
) -> Result<Vec<String>, String> {
    let payloads = render(record, &[Format::Text], speakers)?;
    let raw = target_dir(record, output_dir)?;
    save(record, &payloads, Path::new(raw))
}

fn save(record: &TaskDetail, payloads: &[Payload], dir: &Path) -> Result<Vec<String>, String> {
    let base = match record.summary.name.as_deref() {
        Some("manual" | "mcp" | "ai") | None => "转写结果".to_owned(),
        Some(name) => clean_base(name),
    };
    fs::create_dir_all(dir).map_err(|_| BAD_DIR.to_string())?;
    if !dir.is_dir() {
        return Err(BAD_DIR.into());
    }
    'retry: for number in 0..1000 {
        let tag = if number == 0 { String::new() } else { format!(" ({number})") };
        let tail = payloads
            .iter()
            .map(|payload| {
                payload.suffix.encode_utf16().count() + tag.len() + 1 + payload.extension.len()
            })
            .max()
            .unwrap_or(0);
        if tail > 255 {
            return Err("文件名过长".into());
        }
        let prefix = truncate_utf16(&base, 255 - tail);
        if prefix.is_empty() {
            return Err("文件名过长".into());
        }
        let mut paths = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let path = dir.join(format!("{prefix}{}{tag}.{}", payload.suffix, payload.extension));
            let path_string = match string(&path) {
                Ok(value) => value,
                Err(error) => {
                    cleanup(&paths);
                    return Err(error);
                }
            };
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    cleanup(&paths);
                    continue 'retry;
                }
                Err(_) => {
                    cleanup(&paths);
                    return Err(WRITE_ERROR.into());
                }
            };
            if file.write_all(&payload.bytes).and_then(|_| file.sync_all()).is_err() {
                drop(file);
                let _ = fs::remove_file(&path);
                cleanup(&paths);
                return Err(WRITE_ERROR.into());
            }
            paths.push(path_string);
        }
        return Ok(paths);
    }
    Err("同名文件过多，请选择其他目录".into())
}

// 仅 Windows 10/11（项目的平台约束）。Shell 只展示目录 PIDL，不执行路径。
mod win {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(ptr: *mut c_void);
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
        fn SHOpenFolderAndSelectItems(folder: *const c_void, count: u32, children: *const *const c_void, flags: u32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

    pub(super) fn show_folder(path: &str) -> Result<(), String> {
        const ERROR: &str = "无法打开输出目录，请检查目录是否可用或路径是否过长";
        // 不执行路径，不经 cmd、文件关联或 PATH 查找；只请求 Shell 展示目录 PIDL。
        let init = unsafe { CoInitializeEx(null_mut(), 2) };
        if init < 0 && init as u32 != 0x80010106 { return Err(ERROR.into()); }
        let path = if path.encode_utf16().count() >= 260 { format!(r"\\?\{path}") } else { path.into() };
        let ok = unsafe {
            let pidl = ILCreateFromPathW(wide(&path).as_ptr());
            let ok = !pidl.is_null() && SHOpenFolderAndSelectItems(pidl, 0, null(), 0) >= 0;
            CoTaskMemFree(pidl);
            if init >= 0 { CoUninitialize(); }
            ok
        };
        if ok { Ok(()) } else { Err(ERROR.into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::{FlashParameters, FlashSentence, FlashUsage, FlashWord, PolishStage, TaskSource, TaskStatus, TaskSummary};
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn detail(name: &str, text: &str, output_dir: Option<String>) -> TaskDetail {
        TaskDetail {
            summary: TaskSummary {
                id: "test".into(),
                name: Some(name.into()),
                filename: Some(name.into()),
                source: TaskSource::Manual,
                status: Some(TaskStatus::Completed),
                progress: Some(100),
                polish_stage: Some(PolishStage::Idle),
                error: None,
                model: "test".into(),
                duration_ms: 0,
                paths: Vec::new(),
            },
            text: Some(text.into()),
            polished_text: None,
            parameters: FlashParameters::default(),
            usage: FlashUsage::default(),
            chunks: Vec::new(),
            speakers: Vec::new(),
            output_dir,
            queued_operation: None,
        }
    }

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!("tinggao-输出-{}-{}-{}", std::process::id(),
                crate::log::unix_micros(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn prepare_accepts_direct_paths_and_relative_cwd() {
        let dir = Sandbox::new();
        let elsewhere = Sandbox::new();
        let sub = dir.0.join("中文 目录");
        fs::create_dir(&sub).unwrap();
        let file = sub.join("语音🎙.WAV");
        fs::write(&file, b"not-media").unwrap();
        let (path, output) = prepare(dir.0.to_str().unwrap(), r"中文 目录\语音🎙.WAV", None).unwrap();
        assert_eq!(path, string(&file).unwrap());
        assert_eq!(output, string(&sub.join("语音🎙")).unwrap());
        assert!(!Path::new(&output).exists());
        assert_eq!(prepare(elsewhere.0.to_str().unwrap(), &path, None).unwrap().1, output);
        let explicit = elsewhere.0.join("新输出");
        assert_eq!(
            prepare(dir.0.to_str().unwrap(), &path, Some(explicit.to_str().unwrap())).unwrap().1,
            string(&explicit).unwrap()
        );
        assert_eq!(
            resolve_directory(elsewhere.0.to_str().unwrap(), "相对输出").unwrap(),
            string(&elsewhere.0.join("相对输出")).unwrap()
        );
        assert!(resolve_directory("", "相对输出").is_err());
        assert!(prepare("", "relative.wav", None).is_err());
        assert!(prepare(dir.0.to_str().unwrap(), r"不存在.wav", None).is_err());
        assert!(prepare(dir.0.to_str().unwrap(), sub.to_str().unwrap(), None).is_err());
        assert!(prepare(dir.0.to_str().unwrap(), &path, Some(explicit.join("file").to_str().unwrap())).is_ok());
        fs::write(explicit.parent().unwrap().join("file-or-dir"), b"x").unwrap();
        assert!(prepare(dir.0.to_str().unwrap(), &path, Some(explicit.parent().unwrap().join("file-or-dir").to_str().unwrap())).is_err());
    }

    #[test]
    fn speaker_zero_and_word_ids_are_local_to_the_chunk() {
        let mut record = detail("audio.wav", "前文甲乙。丙结尾", None);
        record.polished_text = Some("规整".into());
        record.chunks = vec![
            FlashChunk {
                index: 1,
                start_ms: 0,
                end_ms: 2000,
                sentences: vec![FlashSentence { text: "甲".into(), speaker_id: Some(0), ..Default::default() }],
            },
            FlashChunk {
                index: 2,
                start_ms: 2000,
                end_ms: 3000,
                sentences: vec![FlashSentence {
                    words: vec![
                        FlashWord { text: "乙".into(), punctuation: "。".into(), speaker_id: Some(0), ..Default::default() },
                        FlashWord { text: "丙".into(), speaker_id: Some(1), ..Default::default() },
                    ],
                    ..Default::default()
                }],
            },
        ];
        let labelled = speaker_text(&record).unwrap();
        assert_eq!(labelled.matches("说话人 0").count(), 2);
        assert!(labelled.contains("分片 2 · 2000–3000 ms · 说话人 0] 乙。"));
        assert!(labelled.starts_with("前文") && labelled.ends_with("说话人 1] 丙结尾"));
        assert_eq!(render_bytes(&record, &[Format::Text], false).unwrap()[0], "前文甲乙。丙结尾".as_bytes());
        let labelled_bytes = String::from_utf8(render_bytes(&record, &[Format::Text], true).unwrap().remove(0)).unwrap();
        assert!(labelled_bytes.contains("说话人 0") && labelled_bytes.contains("说话人 1"));
        assert!(render_bytes(&detail("空.wav", "", None), &[Format::Text], false).is_err());
        assert_eq!(render_bytes(&record, &[Format::PolishedMarkdown], true).unwrap()[0], "规整".as_bytes());
        assert_eq!(render_bytes(&record, &[Format::PolishedText], true).unwrap()[0], "规整".as_bytes());
    }

    fn formats(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn render_bytes(record: &TaskDetail, formats: &[Format], speakers: bool) -> Result<Vec<Vec<u8>>, String> {
        Ok(render(record, formats, speakers)?.into_iter().map(|payload| payload.bytes).collect())
    }

    #[test]
    fn export_creates_missing_directories_and_only_writes_txt() {
        let dir = Sandbox::new();
        let dest = dir.0.join("新").join("输出");
        let mut record = detail("会议.wav", "正文", Some(string(&dest).unwrap()));
        record.polished_text = Some("规整正文".into());
        let payloads = render(&record, &[Format::Text], false).unwrap();
        let first = save(&record, &payloads, &dest).unwrap();
        assert_eq!(first.len(), 1);
        assert!(first[0].ends_with("会议.txt"));
        assert_eq!(fs::read_to_string(&first[0]).unwrap(), "正文");
        let again = export(&record, false, None).unwrap();
        assert_eq!(again.len(), 1);
        assert!(again[0].contains("会议 (1).txt"));
        let override_dir = dir.0.join("另一个");
        let paths = export(&record, false, Some(override_dir.to_str().unwrap())).unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(Path::new(&paths[0]).parent().unwrap(), override_dir.as_path());
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
        assert_eq!(fs::read_dir(&override_dir).unwrap().count(), 1);
        assert!(fs::read_dir(&override_dir).unwrap().all(|entry| {
            entry.unwrap().path().extension().is_some_and(|ext| ext.to_string_lossy() == "txt")
        }));
    }

    #[test]
    fn export_formats_writes_original_and_polished_without_overwrite() {
        let dir = Sandbox::new();
        let dest = dir.0.join("新").join("输出");
        let mut record = detail("会议.wav", "原始正文", Some(string(&dest).unwrap()));
        record.polished_text = Some("# 规整\n\n**正文**".into());
        let all = formats(&["txt", "md", "polished_txt"]);
        let paths = export_formats(&record, &all, false, None).unwrap();
        assert_eq!(paths.len(), 3);
        let raw = paths.iter().find(|p| p.ends_with("会议.txt")).unwrap();
        let md = paths.iter().find(|p| p.ends_with("会议_规整.md")).unwrap();
        let polished_txt = paths.iter().find(|p| p.ends_with("会议_规整.txt")).unwrap();
        assert_eq!(fs::read_to_string(raw).unwrap(), "原始正文");
        assert_eq!(fs::read_to_string(md).unwrap(), "# 规整\n\n**正文**");
        assert_eq!(fs::read_to_string(polished_txt).unwrap(), "# 规整\n\n**正文**");
        let again = export_formats(&record, &all, false, None).unwrap();
        assert_eq!(again.len(), 3);
        assert!(again.iter().any(|p| p.ends_with("会议 (1).txt")));
        assert!(again.iter().any(|p| p.ends_with("会议_规整 (1).md")));
        assert!(again.iter().any(|p| p.ends_with("会议_规整 (1).txt")));
        assert_eq!(fs::read_to_string(raw).unwrap(), "原始正文");
        assert_eq!(fs::read_to_string(md).unwrap(), "# 规整\n\n**正文**");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 6);

        // 任一类格式已有同名文件时，整套格式一起改用下一组后缀，已有文件不被覆盖。
        let other = dir.0.join("冲突");
        let old_raw = other.join("会议.txt");
        let old_md = other.join("会议_规整.md");
        fs::create_dir_all(&other).unwrap();
        fs::write(&old_raw, b"old-raw").unwrap();
        fs::write(&old_md, b"old-md").unwrap();
        let paths = export_formats(&record, &all, false, Some(other.to_str().unwrap())).unwrap();
        assert_eq!(paths.len(), 3);
        assert!(paths.iter().any(|p| p.ends_with("会议 (1).txt")));
        assert!(paths.iter().any(|p| p.ends_with("会议_规整 (1).md")));
        assert!(paths.iter().any(|p| p.ends_with("会议_规整 (1).txt")));
        assert_eq!(fs::read(&old_raw).unwrap(), b"old-raw");
        assert_eq!(fs::read(&old_md).unwrap(), b"old-md");
        assert_eq!(fs::read_dir(&other).unwrap().count(), 5);
    }

    #[test]
    fn export_formats_rejects_invalid_and_missing_polished_without_writing() {
        let dir = Sandbox::new();
        let dest = dir.0.join("不创建");
        let record = detail("会议.wav", "正文", Some(string(&dest).unwrap()));
        let err = export_formats(&record, &formats(&["txt", "md"]), false, None).unwrap_err();
        assert!(err.contains("规整"));
        assert!(!dest.exists());
        let mut blank = detail("会议.wav", "正文", Some(string(&dest).unwrap()));
        blank.polished_text = Some(" \n ".into());
        assert!(export_formats(&blank, &formats(&["md"]), false, None).is_err());
        assert!(!dest.exists());
        for bad in [
            vec![],
            formats(&["json"]),
            formats(&["meta"]),
            formats(&["unknown"]),
            formats(&["txt", "txt"]),
            formats(&["txt", "md", "polished_txt", "txt"]),
        ] {
            assert!(export_formats(&record, &bad, false, None).is_err(), "应拒绝格式 {bad:?}");
        }
        assert!(!dest.exists());
    }

    #[test]
    fn export_formats_speakers_only_affects_original_txt() {
        let dir = Sandbox::new();
        let dest = dir.0.join("输出");
        let mut record = detail("audio.wav", "甲乙", Some(string(&dest).unwrap()));
        record.polished_text = Some("规整稿".into());
        record.chunks = vec![FlashChunk {
            index: 1,
            start_ms: 0,
            end_ms: 1000,
            sentences: vec![FlashSentence { text: "甲乙".into(), speaker_id: Some(0), ..Default::default() }],
        }];
        let paths = export_formats(&record, &formats(&["txt", "md"]), true, None).unwrap();
        let raw = paths.iter().find(|p| p.ends_with("audio.txt")).unwrap();
        let md = paths.iter().find(|p| p.ends_with("audio_规整.md")).unwrap();
        assert!(fs::read_to_string(raw).unwrap().contains("说话人 0"));
        assert_eq!(fs::read_to_string(md).unwrap(), "规整稿");
    }

    #[test]
    fn publish_long_paths_without_overwrite_and_only_txt() {
        let dir = Sandbox::new();
        let dest = dir.0.join("长".repeat(124)).join("🎙".repeat(80));
        fs::create_dir_all(&dest).unwrap();
        let old = dest.join("原稿.txt");
        fs::write(&old, b"old").unwrap();
        let mut record = detail("原稿.mp3", "文字", Some(string(&dest).unwrap()));
        record.summary.source = TaskSource::Mcp;
        let payloads = render(&record, &[Format::Text], false).unwrap();
        let paths = save(&record, &payloads, &dest).unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].contains("原稿 (1).txt") && Path::new(&paths[0]).is_file());
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "文字");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
        let again = save(&record, &payloads, &dest).unwrap();
        assert_eq!(again.len(), 1);
        assert!(again[0].contains("原稿 (2).txt"));
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 3);
        assert!(fs::read_dir(&dest).unwrap().all(|entry| {
            entry.unwrap().path().extension().is_some_and(|ext| ext.to_string_lossy() == "txt")
        }));

        let long_dir = Sandbox::new();
        let long_dest = long_dir.0.join("长".repeat(124)).join("🎙".repeat(80));
        let mut polished = detail(&format!("{}.mp3", "长".repeat(200)), "文字", Some(string(&long_dest).unwrap()));
        polished.polished_text = Some("规整".into());
        let payloads = render(&polished, &[Format::Text, Format::PolishedMarkdown], false).unwrap();
        let paths = save(&polished, &payloads, &long_dest).unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().any(|p| p.ends_with("_规整.md")));
        assert!(paths.iter().all(|p| {
            let name = Path::new(p).file_name().unwrap().to_string_lossy();
            name.encode_utf16().count() <= 255 && Path::new(p).is_file()
        }));
        let raw = paths.iter().find(|p| p.ends_with(".txt")).unwrap();
        let md = paths.iter().find(|p| p.ends_with(".md")).unwrap();
        assert_eq!(fs::read_to_string(raw).unwrap(), "文字");
        assert_eq!(fs::read_to_string(md).unwrap(), "规整");
    }
}
