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

/// 仅导出原文 TXT（可带说话人分片标注），不生成 JSON/meta/Markdown 文件。
fn render(record: &TaskDetail, speakers: bool) -> Result<Vec<u8>, String> {
    let text = record.text.as_deref().unwrap_or_default();
    let labelled = speakers.then(|| speaker_text(record)).flatten();
    let plain = labelled.as_deref().unwrap_or(text);
    let bytes = plain.as_bytes().to_vec();
    if bytes.is_empty() {
        return Err("暂无可导出的内容".into());
    }
    if bytes.len() > MAX_EXPORT_BYTES {
        return Err("导出内容超过大小上限".into());
    }
    Ok(bytes)
}

pub fn export(
    record: &TaskDetail,
    speakers: bool,
    output_dir: Option<&str>,
) -> Result<Vec<String>, String> {
    let raw = output_dir
        .filter(|s| !s.is_empty())
        .or(record.output_dir.as_deref().filter(|s| !s.is_empty()))
        .ok_or("记录没有输出目录，请传入 output_dir")?;
    save(record, speakers, Path::new(raw))
}

fn save(record: &TaskDetail, speakers: bool, dir: &Path) -> Result<Vec<String>, String> {
    let base = match record.summary.name.as_deref() {
        Some("manual" | "mcp" | "ai") | None => "转写结果".to_owned(),
        Some(name) => clean_base(name),
    };
    let data = render(record, speakers)?;
    fs::create_dir_all(dir).map_err(|_| BAD_DIR.to_string())?;
    if !dir.is_dir() {
        return Err(BAD_DIR.into());
    }
    for number in 0..1000 {
        let tag = if number == 0 { String::new() } else { format!(" ({number})") };
        let mut prefix = base.as_str();
        while prefix.encode_utf16().count() + tag.len() + ".txt".len() > 255 {
            let Some((index, _)) = prefix.char_indices().next_back() else {
                return Err("文件名过长".into());
            };
            prefix = &prefix[..index];
        }
        let path = dir.join(format!("{prefix}{tag}.txt"));
        let path_string = string(&path)?;
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(WRITE_ERROR.into()),
        };
        if file.write_all(&data).and_then(|_| file.sync_all()).is_err() {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(WRITE_ERROR.into());
        }
        return Ok(vec![path_string]);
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
        assert_eq!(render(&record, false).unwrap(), "前文甲乙。丙结尾".as_bytes());
        let labelled_bytes = String::from_utf8(render(&record, true).unwrap()).unwrap();
        assert!(labelled_bytes.contains("说话人 0") && labelled_bytes.contains("说话人 1"));
        assert!(render(&detail("空.wav", "", None), false).is_err());
    }

    #[test]
    fn export_creates_missing_directories_and_only_writes_txt() {
        let dir = Sandbox::new();
        let dest = dir.0.join("新").join("输出");
        let record = detail("会议.wav", "正文", Some(string(&dest).unwrap()));
        let first = save(&record, false, &dest).unwrap();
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
        let paths = save(&record, false, &dest).unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].contains("原稿 (1).txt") && Path::new(&paths[0]).is_file());
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "文字");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
        let again = save(&record, false, &dest).unwrap();
        assert_eq!(again.len(), 1);
        assert!(again[0].contains("原稿 (2).txt"));
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 3);
        assert!(fs::read_dir(&dest).unwrap().all(|entry| {
            entry.unwrap().path().extension().is_some_and(|ext| ext.to_string_lossy() == "txt")
        }));
    }
}
