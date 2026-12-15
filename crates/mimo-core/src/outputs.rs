//! 工作区只接受本机盘符路径。检查和实际访问使用同一组句柄，不能用
//! canonicalize + starts_with 后按字符串重新创建文件，也不能复用覆盖式 atomic_write。

use crate::business::{self, Settings};
use crate::constants::{IMPORT_EXTENSIONS, MAX_EXPORT_BYTES};
use crate::queue::{FlashChunk, FlashParameters, FlashUsage, SpeakerRef, TaskDetail, TaskSource};
use serde::Serialize;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use crate::AppState;

const INVALID: &str = "请使用有效的本机路径，不允许设备名、数据流或路径穿越";
const OUTSIDE: &str = "路径不在已授权工作区内";
const NO_ROOT: &str = "请先在应用中授权本机工作区";
const BAD_DIR: &str = "目录不可用或包含链接，请检查工作区和目录权限";
const BAD_INPUT: &str = "请选择工作区内可读的普通音视频文件，不支持链接";
const WRITE_ERROR: &str = "无法保存导出文件，请检查目录权限和可用空间";

fn component(name: &str) -> Result<(), String> {
    let first = name.split('.').next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    let port = first.strip_prefix("COM").or_else(|| first.strip_prefix("LPT"));
    if name.is_empty() || name.ends_with([' ', '.']) || name.encode_utf16().count() > 255
        || name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$")
        || matches!(port, Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
    {
        return Err(INVALID.into());
    }
    Ok(())
}

// 必须在 Path::components 折叠分隔符和点段前检查原文。仅内部构造扩展路径前缀。
fn parse(raw: &str, directory: bool) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.len() > 98304 || raw.encode_utf16().count() > 32760 {
        return Err(INVALID.into());
    }
    let path = raw.replace('/', "\\");
    let absolute = path.as_bytes()[0].is_ascii_alphabetic() && path.as_bytes().get(1..3) == Some(b":\\");
    let tail = if absolute { &path[3..] } else { &path };
    if absolute && directory && tail.is_empty() {
        return Ok(PathBuf::from(path));
    }
    let tail = if directory { tail.strip_suffix('\\').unwrap_or(tail) } else { tail };
    for name in tail.split('\\') {
        component(name)?;
    }
    Ok(if absolute { Path::new(&path[..3]).join(tail) } else { PathBuf::from(tail) })
}

fn string(path: &Path) -> Result<String, String> {
    let s = path.to_str().ok_or(INVALID)?;
    if s.encode_utf16().count() > 32760 {
        return Err("路径过长，请选择较短的目录".into());
    }
    Ok(s.into())
}

fn resolve(root: &Path, base: &Path, raw: &str, directory: bool) -> Result<PathBuf, String> {
    let parsed = parse(raw, directory)?;
    if !parsed.is_absolute() {
        return Ok(base.join(parsed));
    }
    // 只把剩余分量加到受信根上；区分大小写的 NTFS 目录也不能借此改写根。
    let mut parts = parsed.iter();
    for expected in root.iter() {
        let actual = parts.next().ok_or(OUTSIDE)?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(OUTSIDE.into());
        }
    }
    Ok(root.join(parts.as_path()))
}

fn stem(name: &str) -> Result<&str, String> {
    component(name)?;
    let (base, ext) = name.rsplit_once('.').ok_or(BAD_INPUT)?;
    if !IMPORT_EXTENSIONS.iter().any(|s| s.eq_ignore_ascii_case(ext)) {
        return Err(BAD_INPUT.into());
    }
    component(base)?;
    Ok(base)
}

/// 每层固定父目录，子项仅以单一文件名相对父句柄打开，禁止穿过重解析点。
struct Root {
    path: PathBuf,
    ancestors: Vec<File>,
}

impl Root {
    fn new(settings: &Settings) -> Result<Self, String> {
        if settings.workspace.is_empty() {
            return Err(NO_ROOT.into());
        }
        let path = parse(&settings.workspace, true)?;
        if !path.is_absolute() {
            return Err(NO_ROOT.into());
        }
        let drive = &path.to_str().ok_or(INVALID)?[..3];
        let mut ancestors = vec![win::drive(drive)?];
        for part in path.strip_prefix(drive).map_err(|_| INVALID)?.iter() {
            let parent = ancestors.last().ok_or(BAD_DIR)?;
            ancestors.push(win::directory(parent, part.to_str().ok_or(INVALID)?, false)?.ok_or(BAD_DIR)?);
        }
        Ok(Self { path, ancestors })
    }

    fn directory(&self, path: &Path, mode: Mode) -> Result<Vec<File>, String> {
        string(path)?;
        let mut chain = Vec::new();
        for name in path.strip_prefix(&self.path).map_err(|_| OUTSIDE)?.iter() {
            let parent = chain.last().or(self.ancestors.last()).ok_or(BAD_DIR)?;
            match win::directory(parent, name.to_str().ok_or(INVALID)?, matches!(mode, Mode::Create))? {
                Some(file) => chain.push(file),
                None if matches!(mode, Mode::Check) => break,
                None => return Err(BAD_DIR.into()),
            }
        }
        Ok(chain)
    }

    fn input(&self, path: &Path) -> Result<Vec<File>, String> {
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(BAD_INPUT)?;
        stem(name)?;
        let mut chain = self.directory(path.parent().ok_or(BAD_INPUT)?, Mode::Existing)?;
        let parent = chain.last().or(self.ancestors.last()).ok_or(BAD_DIR)?;
        string(path)?;
        let mut file = win::input(parent, name)?;
        // 不能仅凭改名让播放列表、脚本或普通文本进入媒体处理器。
        let mut header = [0; 512];
        let size = file.read(&mut header).map_err(|_| BAD_INPUT)?;
        if !media_header(&header[..size]) {
            return Err(BAD_INPUT.into());
        }
        chain.push(file);
        Ok(chain)
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Existing,
    Check, // 允许尚未创建的输出目录，不在修改设置或入队时写盘
    Create,
}

fn media_header(b: &[u8]) -> bool {
    (matches!(b.get(..4), Some(b"RIFF" | b"RF64" | b"BW64" | b"RIFX")) && matches!(b.get(8..12), Some(b"WAVE" | b"AVI ")))
        || matches!(b.get(4..8), Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip"))
        || matches!(b.get(..4), Some(b"fLaC" | b"OggS" | b"\x1aE\xdf\xa3"))
        || matches!(b.get(..3), Some(b"FLV" | b"ID3"))
        || matches!(b, [0xff, second, ..] if second & 0xe0 == 0xe0)
        || [(0, 188), (4, 192), (0, 204)].iter().any(|&(start, step)| {
            (0..3).all(|i| b.get(start + step * i) == Some(&0x47))
        })
}

pub fn check_settings(settings: &Settings) -> Result<(), String> {
    if settings.workspace.is_empty() && !settings.mcp_enabled && settings.output_dir.is_empty() {
        return Ok(());
    }
    let root = Root::new(settings)?;
    if !settings.output_dir.is_empty() {
        let path = resolve(&root.path, &root.path, &settings.output_dir, true)?;
        root.directory(&path, Mode::Check)?;
    }
    Ok(())
}

pub fn prepare(
    settings: &Settings,
    cwd: &str,
    path: &str,
    output_dir: Option<&str>,
) -> Result<(String, String), String> {
    let root = Root::new(settings)?;
    let base = if Path::new(cwd).is_absolute() {
        resolve(&root.path, &root.path, cwd, true).ok()
            .filter(|dir| root.directory(dir, Mode::Existing).is_ok())
    } else { None }.unwrap_or_else(|| root.path.clone());
    let input = resolve(&root.path, &base, path, false)?;
    let _guard = root.input(&input)?;
    let output = match output_dir.filter(|s| !s.is_empty()) {
        Some(dir) => resolve(&root.path, &base, dir, true)?,
        None if !settings.output_dir.is_empty() => resolve(&root.path, &root.path, &settings.output_dir, true)?,
        None => base.join(stem(input.file_name().and_then(|s| s.to_str()).ok_or(BAD_INPUT)?)?),
    };
    root.directory(&output, Mode::Check)?;
    Ok((string(&input)?, string(&output)?))
}

/// 字符串不是授权凭证。出队后重新验证，并由调用者持有直至转码结束。
pub(crate) fn guard_input(settings: &Settings, path: &str) -> Result<impl Send, String> {
    let root = Root::new(settings)?;
    let input = parse(path, false)?;
    if string(&input)? != path {
        return Err(INVALID.into());
    }
    let chain = root.input(&input)?;
    Ok((root, chain))
}

fn destination(root: &Root, record_dir: Option<&str>, dir: Option<&str>) -> Result<PathBuf, String> {
    let raw = dir.filter(|path| !path.is_empty()).or(record_dir)
        .ok_or("记录没有输出目录")?;
    resolve(&root.path, &root.path, raw, true)
}

pub fn open(handle: &std::sync::Arc<AppState>, record: &TaskDetail) -> Result<(), String> {
    let root = Root::new(&business::load(handle)?)?;
    let dir = destination(&root, record.output_dir.as_deref(), None)?;
    let _guard = root.directory(&dir, Mode::Existing)?;
    win::show_folder(&string(&dir)?)
}

fn append_speaker_part<'a>(
    out: &mut String,
    remaining: &mut &'a str,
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

#[derive(Serialize)]
struct ExportMetadata<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    source: TaskSource,
    model: &'a str,
    duration_ms: u64,
    parameters: &'a FlashParameters,
    usage: &'a FlashUsage,
    speakers: &'a [SpeakerRef],
}

#[derive(Serialize)]
struct ExportJson<'a> {
    #[serde(flatten)]
    metadata: ExportMetadata<'a>,
    text: Option<&'a str>,
    #[serde(rename = "polished_text")]
    polished_text: Option<&'a str>,
    chunks: &'a [FlashChunk],
}

fn render(record: &TaskDetail, formats: &[String], speakers: bool) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    if formats.is_empty() || formats.len() > 4 {
        return Err("请选择导出格式".into());
    }
    let mut result = Vec::new();
    let text = record.text.as_deref().unwrap_or_default();
    let polished = record.polished_text.as_deref().unwrap_or_default();
    let labelled = speakers.then(|| speaker_text(record)).flatten();
    let plain = labelled.as_deref().unwrap_or(text);
    for format in formats {
        let (suffix, bytes) = match format.as_str() {
            "txt" => ("txt", plain.as_bytes().to_vec()),
            "md" => {
                let mut md = format!("# 转写原文\n\n{}\n", plain.replace('\n', "  \n"));
                if !polished.is_empty() {
                    md.push_str(&format!("\n## 规整文本\n\n{polished}\n"));
                }
                ("md", md.into_bytes())
            }
            "json" | "meta" => {
                let metadata = ExportMetadata {
                    id: &record.summary.id,
                    name: record.summary.name.as_deref(),
                    source: record.summary.source,
                    model: &record.summary.model,
                    duration_ms: record.summary.duration_ms,
                    parameters: &record.parameters,
                    usage: &record.usage,
                    speakers: &record.speakers,
                };
                let (suffix, bytes) = if format == "json" {
                    let document = ExportJson {
                        metadata,
                        text: record.text.as_deref(),
                        polished_text: record.polished_text.as_deref(),
                        chunks: &record.chunks,
                    };
                    ("json", serde_json::to_vec_pretty(&document).map_err(|_| "无法生成结构化结果")?)
                } else {
                    ("meta.json", serde_json::to_vec_pretty(&metadata).map_err(|_| "无法生成结构化结果")?)
                };
                (suffix, bytes)
            }
            _ => return Err("仅支持 txt、md、json、meta 导出".into()),
        };
        if result.iter().any(|(ext, _)| *ext == suffix) { return Err("导出格式重复".into()); }
        if bytes.is_empty() { return Err("暂无可导出的内容".into()); }
        if bytes.len() > MAX_EXPORT_BYTES { return Err("导出内容超过大小上限".into()); }
        result.push((suffix, bytes));
    }
    Ok(result)
}

pub fn export(
    handle: &std::sync::Arc<AppState>,
    record: &TaskDetail,
    formats: &[String],
    speakers: bool,
    output_dir: Option<&str>,
) -> Result<Vec<String>, String> {
    save(&business::load(handle)?, record, formats, speakers, output_dir)
}

fn save(settings: &Settings, record: &TaskDetail, formats: &[String], speakers: bool, output_dir: Option<&str>) -> Result<Vec<String>, String> {
    let root = Root::new(settings)?;
    let dir = destination(&root, record.output_dir.as_deref(), output_dir)?;
    let base = match record.summary.name.as_deref() {
        Some("manual" | "mcp" | "ai") | None => "转写结果",
        Some(name) => stem(name)?,
    };
    let payloads = render(record, formats, speakers)?;
    let chain = root.directory(&dir, Mode::Create)?;
    let parent = chain.last().or(root.ancestors.last()).ok_or(BAD_DIR)?;
    let mut staged = Vec::new();
    for (_, data) in &payloads {
        let mut temp = win::Staged::new(parent)?;
        temp.file.write_all(data).and_then(|_| temp.file.sync_all()).map_err(|_| WRITE_ERROR)?;
        staged.push(temp);
    }
    // 不先查询目标是否存在。每个文件按句柄原子改名；任一冲突则整组换号。
    'retry: for number in 0..1000 {
        let mut paths = Vec::new();
        let tag = if number == 0 { String::new() } else { format!(" ({number})") };
        let mut prefix = base;
        while prefix.encode_utf16().count() + tag.len() + ".meta.json".len() > 255 {
            prefix = &prefix[..prefix.char_indices().next_back().ok_or(INVALID)?.0];
        }
        for ((ext, _), temp) in payloads.iter().zip(&staged) {
            let filename = format!("{prefix}{tag}.{ext}");
            component(&filename)?;
            paths.push(string(&dir.join(&filename))?);
            if !temp.publish(parent, &filename)? { continue 'retry; }
        }
        for temp in &mut staged { temp.keep = true; }
        return Ok(paths);
    }
    Err("同名文件过多，请选择其他目录".into())
}

// 仅 Windows 10/11（项目的平台约束）。std 不提供相对目录句柄打开、
// 按句柄无替换改名、稳定的链接数查询，集中封装必要的系统调用。
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::fs::OpenOptions;
    use std::mem::{offset_of, size_of};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicU64, Ordering};

    const READ_ATTR: u32 = 0x80;
    const TRAVERSE: u32 = 0x20;
    const SYNCHRONIZE: u32 = 0x100000;
    const DELETE: u32 = 0x10000;
    const SHARE_READ: u32 = 1;
    // NT 改名时会以 FILE_ADD_FILE 重开目标目录。允许共享写，不共享删除或改名。
    const DIRECTORY_SHARE: u32 = SHARE_READ | 2; // FILE_SHARE_WRITE
    const REPARSE: u32 = 0x400;
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    const FILE_OPEN_IF: u32 = 3;
    const COLLISION: u32 = 0xc0000035;
    const NOT_FOUND: u32 = 0xc0000034;

    #[repr(C)]
    struct UnicodeString { length: u16, capacity: u16, data: *mut u16 }
    #[repr(C)]
    struct Attributes {
        size: u32, parent: RawHandle, name: *mut UnicodeString, flags: u32,
        security: *mut c_void, quality: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    struct IoStatus { status: usize, info: usize }
    #[repr(C)]
    struct Rename { replace: u32, parent: RawHandle, length: u32, name: [u16; 255] }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtCreateFile(out: *mut RawHandle, access: u32, attrs: *mut Attributes, status: *mut IoStatus,
            allocation: *const i64, attributes: u32, share: u32, disposition: u32, options: u32,
            ea: *const c_void, ea_len: u32) -> i32;
        fn NtSetInformationFile(file: RawHandle, status: *mut IoStatus, data: *const c_void, len: u32, class: u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn QueryDosDeviceW(name: *const u16, buffer: *mut u16, len: u32) -> u32;
        fn GetFileInformationByHandle(file: RawHandle, info: *mut [u32; 13]) -> i32;
        fn GetFinalPathNameByHandleW(file: RawHandle, buffer: *mut u16, len: u32, flags: u32) -> u32;
    }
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

    pub(super) fn drive(path: &str) -> Result<File, String> {
        let mut mapping = [0; 1024];
        // 拒绝映射网络盘、SUBST 和任意 DOS 设备别名；只接受本机卷。
        let n = unsafe { QueryDosDeviceW(wide(&path[..2]).as_ptr(), mapping.as_mut_ptr(), mapping.len() as u32) };
        let device = String::from_utf16(mapping[..n as usize].split(|&c| c == 0).next().unwrap_or_default()).map_err(|_| NO_ROOT)?;
        if !device.strip_prefix(r"\Device\HarddiskVolume").is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            || !matches!(unsafe { GetDriveTypeW(wide(path).as_ptr()) }, 2 | 3)
        {
            return Err(NO_ROOT.into());
        }
        let file = OpenOptions::new().access_mode(READ_ATTR | TRAVERSE | SYNCHRONIZE).share_mode(DIRECTORY_SHARE)
            .custom_flags(0x02000000 | 0x00200000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
            .open(format!(r"\\?\{path}")).map_err(|_| BAD_DIR)?;
        check_dir(&file)?;
        Ok(file)
    }

    fn check_dir(file: &File) -> Result<(), String> {
        let meta = file.metadata().map_err(|_| BAD_DIR)?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE != 0 { return Err(BAD_DIR.into()); }
        Ok(())
    }

    fn child(parent: &File, name: &str, access: u32, disposition: u32, directory: bool) -> Result<File, u32> {
        component(name).map_err(|_| 0u32)?;
        let mut buf: Vec<_> = name.encode_utf16().collect();
        let length = (buf.len() * 2) as u16;
        let mut unicode = UnicodeString { length, capacity: length, data: buf.as_mut_ptr() };
        let mut attrs = Attributes {
            size: size_of::<Attributes>() as u32, parent: parent.as_raw_handle(), name: &mut unicode,
            flags: 0x40, // OBJ_CASE_INSENSITIVE
            security: null_mut(), quality: null_mut(),
        };
        let mut handle = null_mut();
        let options = 0x00200000 | 0x20 | if directory { 1 } else { 0x40 }; // OPEN_REPARSE_POINT, SYNCHRONOUS_IO_NONALERT
        let share = if directory { DIRECTORY_SHARE } else if disposition == FILE_CREATE { 0 } else { SHARE_READ };
        // SAFETY: 所有指针指向调用期间存活的缓冲；同步句柄，成功后唯一所有权移交 File。
        let code = unsafe {
            NtCreateFile(&mut handle, access | SYNCHRONIZE | READ_ATTR, &mut attrs, &mut IoStatus::default(),
                null(), 0, share, disposition, options, null(), 0)
        };
        if code < 0 { return Err(code as u32); }
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    pub(super) fn directory(parent: &File, name: &str, create: bool) -> Result<Option<File>, String> {
        let disposition = if create { FILE_OPEN_IF } else { FILE_OPEN };
        match child(parent, name, TRAVERSE, disposition, true) {
            Ok(file) => { check_dir(&file)?; Ok(Some(file)) }
            Err(NOT_FOUND) if !create => Ok(None),
            Err(_) => Err(BAD_DIR.into()),
        }
    }

    fn final_path(file: &File) -> Result<String, String> {
        let mut buf = vec![0; 32768];
        let len = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
        } as usize;
        if len == 0 || len >= buf.len() {
            return Err(BAD_INPUT.into());
        }
        String::from_utf16(&buf[..len]).map_err(|_| BAD_INPUT.into())
    }

    pub(super) fn input(parent: &File, name: &str) -> Result<File, String> {
        let file = child(parent, name, 1, FILE_OPEN, false).map_err(|_| BAD_INPUT)?;
        // 授权目录可能含 8.3 短名。逐层锁定后用同一命名空间核对父目录和文件。
        let expected = Path::new(&final_path(parent)?).join(name);
        // BY_HANDLE_FILE_INFORMATION 为 13 个 DWORD，索引 10 是 nNumberOfLinks。
        let mut info = [0; 13];
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
            || info[0] & (REPARSE | 0x10 | 0x40) != 0 || info[10] != 1
            || !final_path(&file)?.eq_ignore_ascii_case(expected.to_str().ok_or(BAD_INPUT)?)
        {
            return Err(BAD_INPUT.into());
        }
        Ok(file)
    }

    pub(super) struct Staged { pub file: File, pub keep: bool }

    impl Staged {
        pub fn new(parent: &File) -> Result<Self, String> {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            for _ in 0..32 {
                let name = format!(".mimo-{}-{}-{}.tmp", std::process::id(), crate::log::unix_micros(), NEXT.fetch_add(1, Ordering::Relaxed));
                match child(parent, &name, 0x40000000 | DELETE, FILE_CREATE, false) {
                    Ok(file) => return Ok(Self { file, keep: false }),
                    Err(COLLISION) => continue,
                    Err(_) => break,
                }
            }
            Err(WRITE_ERROR.into())
        }

        pub fn publish(&self, parent: &File, name: &str) -> Result<bool, String> {
            component(name)?;
            let mut rename = Rename {
                replace: 0, parent: parent.as_raw_handle(), length: (name.encode_utf16().count() * 2) as u32,
                name: [0; 255],
            };
            for (dest, ch) in rename.name.iter_mut().zip(name.encode_utf16()) { *dest = ch; }
            let len = (offset_of!(Rename, name) as u32 + rename.length).max(size_of::<RawHandle>() as u32 * 3);
            // FileRenameInformation：目标相对固定目录，ReplaceIfExists = FALSE。
            let code = unsafe { NtSetInformationFile(self.file.as_raw_handle(), &mut IoStatus::default(),
                (&rename as *const Rename).cast(), len, 10) };
            if code as u32 == COLLISION { return Ok(false); }
            if code < 0 { return Err(WRITE_ERROR.into()); }
            Ok(true)
        }
    }

    impl Drop for Staged {
        fn drop(&mut self) {
            if !self.keep {
                // FileDispositionInformation 只删除本次新建的对象，绝不按可被替换的名字回滚。
                let delete = 1u8;
                unsafe { NtSetInformationFile(self.file.as_raw_handle(), &mut IoStatus::default(),
                    (&delete as *const u8).cast(), 1, 13); }
            }
        }
    }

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
    use crate::queue::{FlashSentence, FlashWord, PolishStage, TaskStatus, TaskSummary};
    use serde_json::Value;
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
            let path = std::env::temp_dir().join(format!("mimo-输出-{}-{}-{}", std::process::id(),
                crate::log::unix_micros(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn settings(&self) -> Settings {
            Settings { workspace: string(&self.0).unwrap(), ..Settings::default() }
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn reject_ambiguous_and_external_paths_before_io() {
        let root = Path::new(r"C:\授权");
        for bad in [r"\\server\share\1.wav", r"\\?\C:\授权\1.wav", r"\\.\pipe\x",
            r"\??\C:\授权", "//server/share", r"C:1.wav", r"\1.wav", "../x", r"子目录\..\x",
            r"C:\授权外\x", r"C:\授权\a.wav:b", "a.wav::$DATA", "a. ", "a.", "a\0b",
            "a/./b", "a//b", "cOn.wav", "LPT¹.txt", "COM2 .wav", "NUL.tar.gz", "conout$",
            "https://example.com/file.wav", "x?y", "*", ""] {
            assert!(resolve(root, root, bad, false).is_err(), "{bad:?}");
        }
        assert_eq!(resolve(root, root, "c:/授权/新/录音🎙.wav", false).unwrap(), root.join(r"新\录音🎙.wav"));
        assert!(component(&"🎙".repeat(128)).is_err());
        assert!(stem("a.wav.exe").is_err());
        assert!(check_settings(&Settings::default()).is_ok());
        assert!(check_settings(&Settings { mcp_enabled: true, ..Settings::default() }).is_err());
        assert!(prepare(&Settings::default(), "", "1.wav", None).is_err());
    }

    #[test]
    fn short_workspace_alias_keeps_input_checks() {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetShortPathNameW(path: *const u16, buf: *mut u16, size: u32) -> u32;
        }
        let dir = Sandbox::new();
        let long: Vec<_> = dir.0.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut buf = vec![0; 32768];
        let len = unsafe { GetShortPathNameW(long.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        assert!(len > 0 && len < buf.len());
        // 禁用 8.3 名称的卷会原样返回长名。
        let mut settings = dir.settings();
        settings.workspace = String::from_utf16(&buf[..len]).unwrap();
        let file = dir.0.join("录音.wav");
        fs::write(&file, b"RIFF\0\0\0\0WAVE").unwrap();
        let (path, _) = prepare(&settings, "", "录音.wav", None).unwrap();
        drop(guard_input(&settings, &path).unwrap());
        fs::hard_link(&file, dir.0.join("link.wav")).unwrap();
        assert!(guard_input(&settings, &path).is_err());
    }

    #[test]
    fn prepare_is_read_only_and_guard_revalidates_on_dequeue() {
        let dir = Sandbox::new();
        let elsewhere = Sandbox::new();
        let mut settings = dir.settings();
        let sub = dir.0.join("中文 目录");
        fs::create_dir(&sub).unwrap();
        let file = sub.join("语音🎙.WAV");
        fs::write(&file, b"RIFF\0\0\0\0WAVE").unwrap();
        let (path, output) = prepare(&settings, sub.to_str().unwrap(), "语音🎙.WAV", None).unwrap();
        assert_eq!(path, string(&file).unwrap());
        assert_eq!(output, string(&sub.join("语音🎙")).unwrap());
        assert!(!Path::new(&output).exists());
        assert_eq!(prepare(&settings, elsewhere.0.to_str().unwrap(), &path, None).unwrap().1,
            string(&dir.0.join("语音🎙")).unwrap());
        assert!(prepare(&settings, "", &path, elsewhere.0.to_str()).is_err());
        let lock = guard_input(&settings, &path).unwrap();
        assert!(fs::rename(&file, sub.join("other.wav")).is_err());
        assert!(fs::rename(&sub, dir.0.join("other")).is_err());
        drop(lock);
        fs::hard_link(&file, dir.0.join("别名.wav")).unwrap();
        assert!(guard_input(&settings, &path).is_err());
        fs::remove_file(dir.0.join("别名.wav")).unwrap();
        fs::write(&file, b"#EXTM3U\n").unwrap();
        assert!(guard_input(&settings, &path).is_err());
        settings.output_dir = path;
        assert!(check_settings(&settings).is_err());
    }

    #[test]
    fn reparse_points_are_not_followed_when_links_are_available() {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        let dir = Sandbox::new();
        let outside = Sandbox::new();
        let settings = dir.settings();
        let file = outside.0.join("a.mp3");
        fs::write(&file, b"ID3data").unwrap();
        if symlink_file(&file, dir.0.join("a.mp3")).is_ok() {
            assert!(prepare(&settings, "", "a.mp3", None).is_err());
        }
        if symlink_dir(&outside.0, dir.0.join("link")).is_ok() {
            assert!(prepare(&settings, "", "link/a.mp3", None).is_err());
            let record = detail("a.mp3", "x", Some("link/sub".into()));
            assert!(save(&settings, &record, &["txt".into()], false, None).is_err());
            assert!(!outside.0.join("sub").exists());
        }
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
        assert_eq!(render(&record, &["txt".into()], false).unwrap()[0].1, "前文甲乙。丙结尾".as_bytes());
        assert!(render(&record, &["txt".into(), "exe".into()], true).is_err());
        assert!(render(&record, &["txt".into(), "txt".into()], false).is_err());
    }

    #[test]
    fn export_to_guarded_input_directory_keeps_input_and_parent_locked() {
        let dir = Sandbox::new();
        let settings = dir.settings();
        for dest in [dir.0.clone(), dir.0.join("子目录")] {
            fs::create_dir_all(&dest).unwrap();
            let input = dest.join("会议.wav");
            fs::write(&input, b"RIFF\0\0\0\0WAVE").unwrap();
            let guard = guard_input(&settings, input.to_str().unwrap()).unwrap();
            let row = detail("会议.wav", "正文", Some(string(&dest).unwrap()));
            let paths = save(&settings, &row, &["txt".into()], false, None).unwrap();
            assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "正文");
            assert!(fs::rename(&input, dest.join("other.wav")).is_err());
            assert!(fs::OpenOptions::new().write(true).open(&input).is_err());
            assert!(fs::rename(&dest, dest.with_extension("moved")).is_err());
            drop(guard);
            fs::rename(&input, dest.join("other.wav")).unwrap();
        }
    }

    #[test]
    fn publish_long_paths_without_overwrite_or_partial_sets() {
        let dir = Sandbox::new();
        let settings = dir.settings();
        let dest = dir.0.join("长".repeat(124)).join("🎙".repeat(80));
        fs::create_dir_all(&dest).unwrap();
        let old = dest.join("原稿.json");
        fs::write(&old, b"old").unwrap();
        let mut record = detail("原稿.mp3", "文字", Some(string(&dest).unwrap()));
        record.summary.source = TaskSource::Mcp;
        let formats = ["txt", "md", "json", "meta"].map(String::from);
        let paths = save(&settings, &record, &formats, false, None).unwrap();
        assert_eq!(paths.len(), 4);
        assert!(paths.iter().all(|p| p.contains("原稿 (1).") && Path::new(p).is_file()));
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "文字");
        let structured: Value = serde_json::from_slice(&fs::read(&paths[2]).unwrap()).unwrap();
        assert_eq!(structured["text"], "文字");
        assert!(structured.get("qwen_key").is_none());
        let meta: Value = serde_json::from_slice(&fs::read(&paths[3]).unwrap()).unwrap();
        assert!(meta.get("text").is_none());
        assert_eq!(meta["model"], "test");
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 5);
        let again = save(&settings, &record, &formats, false, None).unwrap();
        assert!(again.iter().all(|p| p.contains("原稿 (2).")));
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 9);
    }
}
