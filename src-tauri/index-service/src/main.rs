//! Windows 索引服务：以 LocalSystem 运行，只提供 NTFS 卷的枚举与变更日志读取。
//!
//! 主程序（普通权限）通过命名管道请求数据；本服务不读文件内容、不返回卷句柄，
//! 也不接受任意路径，只接受盘符（如 `C:`）。
//!
//! 命令行：
//! - `reminder-index-svc --install`   安装并启动服务（需管理员）
//! - `reminder-index-svc --uninstall` 停止并删除服务（需管理员）
//! - 无参数                             由 SCM 启动

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod imp {
    use std::ffi::OsString;
    use std::mem::size_of;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::{json, Value};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, BOOL, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, ReadFile, WriteFile,
        FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Ioctl::{
        FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0,
        READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, NAMED_PIPE_MODE,
        PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW,
        OpenServiceW, StartServiceW, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE,
        SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONTROL_STOP, SERVICE_ERROR_NORMAL,
        SERVICE_STATUS, SERVICE_STOP, SERVICE_WIN32_OWN_PROCESS,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows_service::service::{ServiceControl, ServiceStatus, ServiceType};
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::{define_windows_service, service_dispatcher};

    pub const SERVICE_NAME: &str = "ReminderIndexSvc";
    const PIPE_NAME: &str = r"\\.\pipe\reminder-index";
    const SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;IU)";
    const MAX_FRAME: usize = 8 * 1024 * 1024;

    static STOP: AtomicBool = AtomicBool::new(false);
    /// 并发实例上限（含等待连接的监听实例）：每个实例独占一个线程，
    /// 维持在少量实例即可让监听实例始终可用，同时避免线程无限增长。
    const MAX_ACTIVE: usize = 4;
    static ACTIVE: AtomicUsize = AtomicUsize::new(0);

    /// 连接计数守卫：线程退出（含 panic）时归还名额。
    struct ActiveGuard;

    impl ActiveGuard {
        fn new() -> Self {
            ACTIVE.fetch_add(1, Ordering::SeqCst);
            Self
        }
    }

    impl Drop for ActiveGuard {
        fn drop(&mut self) {
            ACTIVE.fetch_sub(1, Ordering::SeqCst);
        }
    }

    define_windows_service!(ffi_service_main, service_main);

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|item| item == "--install") {
            match install() {
                Ok(()) => println!("索引服务安装成功"),
                Err(error) => eprintln!("索引服务安装失败: {error}"),
            }
            return;
        }
        if args.iter().any(|item| item == "--uninstall") {
            match uninstall() {
                Ok(()) => println!("索引服务已卸载"),
                Err(error) => eprintln!("索引服务卸载失败: {error}"),
            }
            return;
        }
        let _ = service_dispatcher::start(SERVICE_NAME, ffi_service_main);
    }

    fn service_main(_args: Vec<OsString>) {
        let _ = run_service();
    }

    fn run_service() -> windows_service::Result<()> {
        let handler = service_control_handler::register(SERVICE_NAME, |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                STOP.store(true, Ordering::SeqCst);
                poke_pipe();
                ServiceControlHandlerResult::NoError
            }
            _ => ServiceControlHandlerResult::NotImplemented,
        })?;
        handler.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: windows_service::service::ServiceState::Running,
            controls_accepted: windows_service::service::ServiceControlAccept::STOP,
            exit_code: windows_service::service::ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        })?;

        let sddl = HSTRING::from(SDDL);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            let _ = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            );
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: BOOL(0),
        };
        while !STOP.load(Ordering::SeqCst) {
            if ACTIVE.load(Ordering::SeqCst) >= MAX_ACTIVE {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            let pipe = unsafe {
                CreateNamedPipeW(
                    &HSTRING::from(PIPE_NAME),
                    PIPE_ACCESS_DUPLEX,
                    NAMED_PIPE_MODE(PIPE_TYPE_BYTE.0 | PIPE_READMODE_BYTE.0 | PIPE_WAIT.0),
                    PIPE_UNLIMITED_INSTANCES,
                    64 * 1024,
                    64 * 1024,
                    0,
                    Some(&attributes),
                )
            };
            if pipe.is_invalid() {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            // 连接后立即创建下一个实例，并在独立线程中服务该连接，
            // 避免并发客户端遇到 ERROR_PIPE_BUSY（监听实例始终可用）。
            let raw = pipe.0 as usize;
            std::thread::spawn(move || serve_pipe(raw));
        }
        unsafe {
            if !descriptor.0.is_null() {
                let _ = LocalFree(HLOCAL(descriptor.0));
            }
        }
        let _ = handler.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: windows_service::service::ServiceState::Stopped,
            controls_accepted: windows_service::service::ServiceControlAccept::empty(),
            exit_code: windows_service::service::ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });
        Ok(())
    }

    fn serve_pipe(raw: usize) {
        let _guard = ActiveGuard::new();
        let pipe = HANDLE(raw as *mut core::ffi::c_void);
        unsafe {
            let _ = ConnectNamedPipe(pipe, None);
            if !STOP.load(Ordering::SeqCst) {
                serve_connection(pipe);
            }
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
    }

    fn poke_pipe() {
        unsafe {
            if let Ok(handle) = CreateFileW(
                &HSTRING::from(PIPE_NAME),
                windows::Win32::Foundation::GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) {
                let _ = CloseHandle(handle);
            }
        }
    }

    fn serve_connection(pipe: HANDLE) {
        let mut buffer: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 16384];
        loop {
            let mut read = 0u32;
            let ok = unsafe { ReadFile(pipe, Some(&mut chunk), Some(&mut read), None) };
            if ok.is_err() || read == 0 {
                return;
            }
            buffer.extend_from_slice(&chunk[..read as usize]);
            if buffer.len() > MAX_FRAME {
                return;
            }
            while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = buffer.drain(..=index).collect();
                let text = String::from_utf8_lossy(&line[..line.len() - 1]);
                let response = match serde_json::from_str::<Value>(&text) {
                    Ok(request) => handle_request(&request),
                    Err(_) => json!({"ok": false, "error": "请求格式错误"}),
                };
                let mut payload = serde_json::to_vec(&response).unwrap_or_default();
                payload.push(b'\n');
                let mut written = 0u32;
                if unsafe { WriteFile(pipe, Some(&payload), Some(&mut written), None) }.is_err() {
                    return;
                }
            }
        }
    }

    fn handle_request(request: &Value) -> Value {
        match request
            .get("cmd")
            .and_then(|value| value.as_str())
            .unwrap_or("")
        {
            "ping" => json!({"ok": true, "version": env!("CARGO_PKG_VERSION")}),
            "volumes" => match list_volumes() {
                Ok(volumes) => json!({"ok": true, "volumes": volumes}),
                Err(error) => json!({"ok": false, "error": error}),
            },
            "enum" => {
                let drive = request
                    .get("drive")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let start = request
                    .get("start")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0);
                match enumerate_volume(drive, start) {
                    Ok((records, next)) => json!({"ok": true, "records": records, "next": next}),
                    Err(error) => json!({"ok": false, "error": error}),
                }
            }
            "usn" => {
                let drive = request
                    .get("drive")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let journal = request
                    .get("journal")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0);
                let start = request
                    .get("start")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0);
                match read_usn(drive, journal, start) {
                    Ok((journal_id, records, next)) => {
                        json!({"ok": true, "journal": journal_id, "records": records, "next": next})
                    }
                    Err(error) => json!({"ok": false, "error": error}),
                }
            }
            _ => json!({"ok": false, "error": "未知命令"}),
        }
    }

    fn list_volumes() -> Result<Vec<String>, String> {
        let mask = unsafe { GetLogicalDrives() };
        let mut drives = Vec::new();
        for index in 0..26 {
            if mask & (1 << index) == 0 {
                continue;
            }
            let letter = (b'A' + index as u8) as char;
            let root = HSTRING::from(format!("{letter}:\\"));
            let drive_type = unsafe { GetDriveTypeW(&root) };
            if drive_type != 3 {
                continue;
            }
            let mut fs = [0u16; 16];
            let mut serial = 0u32;
            let mut max_len = 0u32;
            let mut flags = 0u32;
            let ok = unsafe {
                GetVolumeInformationW(
                    &root,
                    None,
                    Some(&mut serial),
                    Some(&mut max_len),
                    Some(&mut flags),
                    Some(&mut fs),
                )
            };
            if ok.is_err() {
                continue;
            }
            let name = String::from_utf16_lossy(&fs);
            let name = name.trim_end_matches('\0').to_string();
            if name.eq_ignore_ascii_case("NTFS") {
                drives.push(format!("{letter}:"));
            }
        }
        Ok(drives)
    }

    fn open_volume(drive: &str) -> Result<HANDLE, String> {
        if drive.len() != 2 || !drive.ends_with(':') {
            return Err("无效盘符".to_string());
        }
        let path = HSTRING::from(format!("\\\\.\\{drive}"));
        unsafe {
            CreateFileW(
                &path,
                windows::Win32::Foundation::GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .map_err(|_| format!("打开卷失败：{drive}"))
        }
    }

    fn enumerate_volume(drive: &str, start: u64) -> Result<(Vec<Value>, u64), String> {
        let handle = open_volume(drive)?;
        let mut buffer = vec![0u8; 1 << 20];
        let data = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: start,
            LowUsn: 0,
            HighUsn: i64::MAX,
        };
        let mut returned = 0u32;
        let result = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_ENUM_USN_DATA,
                Some(&data as *const _ as *const core::ffi::c_void),
                size_of::<MFT_ENUM_DATA_V0>() as u32,
                Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
                buffer.len() as u32,
                Some(&mut returned),
                None,
            )
        };
        unsafe {
            let _ = CloseHandle(handle);
        }
        if result.is_err() || returned < 8 {
            return Ok((Vec::new(), 0));
        }
        let next = u64::from_le_bytes(buffer[0..8].try_into().unwrap());
        let records = parse_records(&buffer[8..returned as usize]);
        Ok((records, next))
    }

    fn read_usn(drive: &str, journal: u64, start: u64) -> Result<(u64, Vec<Value>, u64), String> {
        let handle = open_volume(drive)?;
        let mut journal_data = USN_JOURNAL_DATA_V0::default();
        let mut returned = 0u32;
        let query = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some(&mut journal_data as *mut _ as *mut core::ffi::c_void),
                size_of::<USN_JOURNAL_DATA_V0>() as u32,
                Some(&mut returned),
                None,
            )
        };
        if query.is_err() {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err("查询变更日志失败".to_string());
        }
        let journal_id = journal_data.UsnJournalID;
        let cursor = if start == 0 || journal == 0 || journal != journal_id {
            journal_data.NextUsn as u64
        } else {
            start
        };
        let data = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: cursor as i64,
            ReasonMask: 0xFFFF_FFFF,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 0,
            UsnJournalID: journal_id,
        };
        let mut buffer = vec![0u8; 1 << 20];
        let read = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_READ_USN_JOURNAL,
                Some(&data as *const _ as *const core::ffi::c_void),
                size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
                buffer.len() as u32,
                Some(&mut returned),
                None,
            )
        };
        unsafe {
            let _ = CloseHandle(handle);
        }
        if read.is_err() || returned < 8 {
            return Ok((journal_id, Vec::new(), cursor));
        }
        let next = u64::from_le_bytes(buffer[0..8].try_into().unwrap());
        let records = parse_records(&buffer[8..returned as usize]);
        Ok((journal_id, records, next))
    }

    /// 解析 USN_RECORD（V2/V3 公共前缀）；返回 [frn, parent, isDir, reason, name]。
    fn parse_records(bytes: &[u8]) -> Vec<Value> {
        let mut records = Vec::new();
        let mut offset = 0usize;
        while offset + 4 <= bytes.len() {
            let length = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            if length < 8 || offset + length > bytes.len() {
                break;
            }
            let record = &bytes[offset..offset + length];
            if record.len() >= 60 {
                let frn = u64::from_le_bytes(record[8..16].try_into().unwrap());
                let parent = u64::from_le_bytes(record[16..24].try_into().unwrap());
                let reason = u32::from_le_bytes(record[40..44].try_into().unwrap());
                let attributes = u32::from_le_bytes(record[52..56].try_into().unwrap());
                let name_len = u16::from_le_bytes(record[56..58].try_into().unwrap()) as usize;
                let name_off = u16::from_le_bytes(record[58..60].try_into().unwrap()) as usize;
                if name_off + name_len <= record.len() {
                    let units: Vec<u16> = record[name_off..name_off + name_len]
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect();
                    let name = String::from_utf16_lossy(&units);
                    let is_dir = attributes & 0x10 != 0;
                    records.push(json!([frn, parent, is_dir, reason, name]));
                }
            }
            offset += length;
        }
        records
    }

    fn install() -> Result<(), String> {
        let current = std::env::current_exe().map_err(|error| error.to_string())?;
        let program_files = std::env::var("ProgramFiles").map_err(|error| error.to_string())?;
        let target_dir = PathBuf::from(program_files).join("reminder-app-index");
        std::fs::create_dir_all(&target_dir).map_err(|error| error.to_string())?;
        let target = target_dir.join("reminder-index-svc.exe");
        if current != target {
            std::fs::copy(&current, &target).map_err(|error| error.to_string())?;
        }
        let target_wide = HSTRING::from(target.to_string_lossy().to_string());
        unsafe {
            let scm = OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)
                .map_err(|error| error.to_string())?;
            let service = CreateServiceW(
                scm,
                &HSTRING::from(SERVICE_NAME),
                &HSTRING::from("Reminder Index Service"),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                &target_wide,
                None,
                None,
                None,
                None,
                None,
            );
            let handle = match service {
                Ok(handle) => handle,
                Err(_) => OpenServiceW(scm, &HSTRING::from(SERVICE_NAME), SERVICE_ALL_ACCESS)
                    .map_err(|error| error.to_string())?,
            };
            let _ = StartServiceW(handle, None);
            let _ = CloseServiceHandle(handle);
            let _ = CloseServiceHandle(scm);
        }
        Ok(())
    }

    fn uninstall() -> Result<(), String> {
        unsafe {
            let scm = OpenSCManagerW(None, None, SC_MANAGER_CONNECT)
                .map_err(|error| error.to_string())?;
            let service = OpenServiceW(
                scm,
                &HSTRING::from(SERVICE_NAME),
                SERVICE_STOP | SERVICE_ALL_ACCESS,
            )
            .map_err(|error| error.to_string())?;
            let mut status = SERVICE_STATUS::default();
            let _ = ControlService(service, SERVICE_CONTROL_STOP, &mut status);
            let _ = DeleteService(service);
            let _ = CloseServiceHandle(service);
            let _ = CloseServiceHandle(scm);
        }
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    imp::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("索引服务仅支持 Windows");
}
