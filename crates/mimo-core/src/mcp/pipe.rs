//! 不用端口、发现文件或可重放的口令。Windows 内核提供两端的进程 ID；
//! 双向核验用户 SID 和程序路径后才传 cwd 或请求。DACL 不使用默认的 Everyone 读权限。
use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr;
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    descriptor: *mut c_void,
    inherit: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> RawHandle;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
    fn QueryFullProcessImageNameW(process: RawHandle, flags: u32, path: *mut u16, size: *mut u32) -> i32;
    fn GetNamedPipeClientProcessId(pipe: RawHandle, pid: *mut u32) -> i32;
    fn GetNamedPipeServerProcessId(pipe: RawHandle, pid: *mut u32) -> i32;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: RawHandle, access: u32, token: *mut RawHandle) -> i32;
    fn GetTokenInformation(token: RawHandle, class: u32, data: *mut c_void, size: u32, used: *mut u32) -> i32;
    fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl: *const u16, revision: u32, descriptor: *mut *mut c_void, size: *mut u32,
    ) -> i32;
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn user_sid(process: RawHandle) -> io::Result<String> {
    // TOKEN_USER 以 SID_AND_ATTRIBUTES.Sid 指针起始，后随不超过 68 字节的 SID。
    // 用指针宽度对齐的缓冲区，指针只在缓冲区存活期间使用。
    let mut data = [0usize; 32];
    let mut token = ptr::null_mut();
    let mut text = ptr::null_mut();
    unsafe {
        check(OpenProcessToken(process, 0x0008 /* TOKEN_QUERY */, &mut token))?;
        let token = OwnedHandle::from_raw_handle(token);
        check(GetTokenInformation(token.as_raw_handle(), 1 /* TokenUser */, data.as_mut_ptr().cast(),
            std::mem::size_of_val(&data) as u32, &mut 0))?;
        check(ConvertSidToStringSidW(data[0] as *mut c_void, &mut text))?;
        // ConvertSidToStringSidW 成功返回 LocalAlloc 分配的 NUL 结尾字符串。
        let mut len = 0;
        while *text.add(len) != 0 { len += 1; }
        let sid = String::from_utf16(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        sid.map_err(|_| io::ErrorKind::InvalidData.into())
    }
}

fn image(process: RawHandle) -> io::Result<Vec<u16>> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    unsafe { check(QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len))?; }
    buf.truncate(len as usize);
    Ok(buf)
}

pub(super) struct Endpoint {
    name: String,
    sid: String,
    image: Vec<u16>,
}

impl Endpoint {
    pub(super) fn current() -> io::Result<Self> {
        let process = unsafe { GetCurrentProcess() }; // 伪句柄，不关闭
        let sid = user_sid(process)?;
        Ok(Self { name: format!(r"\\.\pipe\mimo-asr-mcp-v1-{sid}"), sid, image: image(process)? })
    }

    pub(super) fn listen(&self, first: bool) -> io::Result<NamedPipeServer> {
        let sddl: Vec<_> = format!("D:P(A;;GA;;;{})\0", self.sid).encode_utf16().collect();
        let mut attrs = SecurityAttributes {
            length: std::mem::size_of::<SecurityAttributes>() as u32,
            descriptor: ptr::null_mut(),
            inherit: 0,
        };
        // CreateNamedPipeW 同步复制安全描述符；无论创建成功与否都释放原内存。
        unsafe {
            check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(), 1, &mut attrs.descriptor, ptr::null_mut(),
            ))?;
            let result = ServerOptions::new().first_pipe_instance(first).reject_remote_clients(true)
                .create_with_security_attributes_raw(&self.name, ptr::addr_of_mut!(attrs).cast());
            LocalFree(attrs.descriptor);
            result
        }
    }

    pub(super) fn verify_client(&self, pipe: &NamedPipeServer) -> io::Result<()> {
        let mut pid = 0;
        unsafe { check(GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid))?; }
        self.verify(pid)
    }

    pub(super) fn open(&self) -> io::Result<NamedPipeClient> {
        // Tokio 默认 SECURITY_IDENTIFICATION，不授予服务端模拟调用者的权限。
        let pipe = ClientOptions::new().open(&self.name)?;
        let mut pid = 0;
        unsafe { check(GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid))?; }
        self.verify(pid)?;
        Ok(pipe)
    }

    fn verify(&self, pid: u32) -> io::Result<()> {
        let handle = unsafe { OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, 0, pid) };
        if handle.is_null() { return Err(io::Error::last_os_error()); }
        let process = unsafe { OwnedHandle::from_raw_handle(handle) };
        if user_sid(process.as_raw_handle())? != self.sid || image(process.as_raw_handle())? != self.image {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_identity_and_exclusive_owner() {
        let mut endpoint = Endpoint::current().unwrap();
        endpoint.name.push_str(&format!("-test-{}", std::process::id()));
        let server = endpoint.listen(true).unwrap();
        assert!(endpoint.listen(true).is_err());
        let _client = endpoint.open().unwrap();
        server.connect().await.unwrap();
        endpoint.verify_client(&server).unwrap();
        endpoint.sid.push('0');
        assert!(endpoint.verify_client(&server).is_err());
    }
}
