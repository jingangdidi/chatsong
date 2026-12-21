//! Windows 10 22H2, local NTFS. This backend adds persistent inheritable ACEs.
//! It is a write restriction for ordinary tools, not a hostile-code boundary.

use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io::{self, Read},
    mem::{size_of, size_of_val, zeroed},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output},
    ptr::{addr_of, null, null_mut},
    sync::Mutex,
    thread,
};

use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{JobObjects::*, Threading::*},
};

use crate::error::MyError;

type Result<T> = std::result::Result<T, MyError>;
static SETUP: Mutex<()> = Mutex::new(());

fn fail(info: impl Into<String>) -> MyError {
    MyError::CommandError { info: info.into() }
}

fn invalid(para: impl Into<String>) -> MyError {
    MyError::ParaError { para: para.into() }
}

fn io_err(e: io::Error) -> MyError {
    fail(format!("Windows sandbox: {e}"))
}

fn check(ok: i32, name: &str) -> Result<()> {
    if ok == 0 {
        let e = io::Error::last_os_error();
        return Err(fail(format!("{name}: {e}")));
    }
    Ok(())
}

fn status(code: u32, name: &str) -> Result<()> {
    if code != ERROR_SUCCESS {
        return Err(fail(format!(
            "{name}: {}",
            io::Error::from_raw_os_error(code as i32)
        )));
    }
    Ok(())
}

fn wide(s: &OsStr) -> Result<Vec<u16>> {
    let mut v: Vec<_> = s.encode_wide().collect();
    if v.contains(&0) {
        return Err(invalid("embedded NUL"));
    }
    v.push(0);
    Ok(v)
}

// LocalAlloc allocations returned by the security APIs.
struct Local(*mut std::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn sid(text: &str) -> Result<Local> {
    let mut p = null_mut();
    let s = wide(OsStr::new(text))?;
    unsafe {
        check(ConvertStringSidToSidW(s.as_ptr(), &mut p), "ConvertStringSidToSidW")?;
    }
    Ok(Local(p))
}

fn base_token() -> Result<(OwnedHandle, Vec<u8>)> {
    unsafe {
        let mut h = null_mut();
        check(
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
                &mut h,
            ),
            "OpenProcessToken",
        )?;
        let token = OwnedHandle::from_raw_handle(h);
        let mut n = 0;
        GetTokenInformation(h, TokenUser, null_mut(), 0, &mut n);
        if n < size_of::<TOKEN_USER>() as u32 {
            return Err(io_err(io::Error::last_os_error()));
        }
        let mut buf = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
        check(GetTokenInformation(h, TokenUser, buf.as_mut_ptr().cast(), n, &mut n), "TokenUser")?;
        let user = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let bytes = std::slice::from_raw_parts(user.cast::<u8>(), GetLengthSid(user) as usize);
        Ok((token, bytes.to_vec()))
    }
}

// Stable per user, canonical path and NTFS object. No writable SID database.
fn root_sid(user: &[u8], dir: &Path, id: &BY_HANDLE_FILE_INFORMATION) -> Result<Local> {
    let mut hash = Sha256::new();
    hash.update(b"chatsong/windows-unelevated/root/v1\0");
    hash.update(user);
    for part in [id.dwVolumeSerialNumber, id.nFileIndexHigh, id.nFileIndexLow] {
        hash.update(part.to_le_bytes());
    }
    for unit in dir.as_os_str().encode_wide() {
        hash.update(unit.to_le_bytes());
    }
    let bytes = hash.finalize();
    let word = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    sid(&format!(
        "S-1-5-21-{}-{}-{}-{}",
        word(0),
        word(4),
        word(8),
        word(12)
    ))
}

fn open_root(dir: &Path, access: u32) -> Result<(File, BY_HANDLE_FILE_INFORMATION)> {
    let file = OpenOptions::new()
        .access_mode(access | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dir)
        .map_err(|e| fail(format!("open {}: {e}", dir.display())))?;
    unsafe {
        let h = file.as_raw_handle();
        let mut id: BY_HANDLE_FILE_INFORMATION = zeroed();
        check(GetFileInformationByHandle(h, &mut id), "GetFileInformationByHandle")?;
        if id.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != FILE_ATTRIBUTE_DIRECTORY {
            return Err(invalid(format!("invalid directory: {}", dir.display())));
        }
        let mut name = [0u16; 32];
        check(
            GetVolumeInformationByHandleW(
                h,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                name.as_mut_ptr(),
                name.len() as u32,
            ),
            "GetVolumeInformationByHandleW",
        )?;
        if !name.starts_with(&[78, 84, 70, 83, 0]) {
            // NTFS
            return Err(invalid("writable paths require NTFS"));
        }
        let mut buf = vec![0u16; 32768];
        let n = GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) as usize;
        if n == 0 || n >= buf.len() || OsString::from_wide(&buf[..n]) != dir.as_os_str() {
            return Err(invalid(format!("directory changed: {}", dir.display())));
        }
        Ok((file, id))
    }
}

// Only a matching, direct, inheritable allow ACE counts. No grants to Users or Everyone.
fn ensure_grant(dir: &Path, file: &File, cap: &Local) -> Result<()> {
    const MASK: u32 = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE;
    const INHERIT: u32 = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
    unsafe {
        let mut acl = null_mut();
        let mut sd = null_mut();
        status(
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut acl,
                null_mut(),
                &mut sd,
            ),
            "GetSecurityInfo",
        )?;
        let _sd = Local(sd);
        if acl.is_null() || IsValidAcl(acl) == 0 {
            return Err(invalid(format!("missing or invalid DACL: {}", dir.display())));
        }
        for i in 0..(*acl).AceCount {
            let mut p = null_mut();
            check(GetAce(acl, u32::from(i), &mut p), "GetAce")?;
            let hdr = &*p.cast::<ACE_HEADER>();
            if hdr.AceType != 0 || u32::from(hdr.AceFlags) != INHERIT {
                continue;
            }
            let ace = p.cast::<ACCESS_ALLOWED_ACE>();
            let who = addr_of!((*ace).SidStart).cast_mut().cast();
            if EqualSid(who, cap.0) != 0 && (*ace).Mask & MASK == MASK {
                return Ok(());
            }
        }
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: MASK,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: INHERIT,
            Trustee: TRUSTEE_W {
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: cap.0.cast(),
                ..zeroed()
            },
        };
        let mut new_acl = null_mut();
        status(SetEntriesInAclW(1, &entry, acl, &mut new_acl), "SetEntriesInAclW")?;
        let _new = Local(new_acl.cast());
        status(
            SetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                new_acl,
                null_mut(),
            ),
            "SetSecurityInfo",
        )?;
    }
    Ok(())
}

fn logon_group(token: &OwnedHandle) -> Result<Vec<usize>> {
    unsafe {
        let h = token.as_raw_handle();
        let mut n = 0u32;

        GetTokenInformation(h, TokenLogonSid, null_mut(), 0, &mut n);

        if n < size_of::<TOKEN_GROUPS>() as u32 {
            return Err(fail(format!("TokenLogonSid size: {}", io::Error::last_os_error())));
        }

        let mut data = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];

        check(
            GetTokenInformation(
                h,
                TokenLogonSid,
                data.as_mut_ptr().cast(),
                n,
                &mut n,
            ),
            "TokenLogonSid",
        )?;

        let groups = &*data.as_ptr().cast::<TOKEN_GROUPS>();

        if groups.GroupCount != 1
            || groups.Groups[0].Sid.is_null()
            || IsValidSid(groups.Groups[0].Sid) == 0
        {
            return Err(fail("expected exactly one valid Windows logon SID"));
        }

        Ok(data)
    }
}

fn set_child_default_dacl(token: &OwnedHandle, logon_sid: PSID) -> Result<()> {
    let owner_rights = sid("S-1-3-4")?;

    unsafe {
        let rules = [
            (logon_sid, GENERIC_ALL),
            (owner_rights.0, READ_CONTROL),
        ]
        .map(|(who, mask)| EXPLICIT_ACCESS_W {
            grfAccessPermissions: mask,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: 0,
            Trustee: TRUSTEE_W {
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: who.cast(),
                ..zeroed()
            },
        });

        let mut acl = null_mut();

        status(
            SetEntriesInAclW(
                rules.len() as u32,
                rules.as_ptr(),
                null(),
                &mut acl,
            ),
            "SetEntriesInAclW(child default DACL)",
        )?;

        let _allocation = Local(acl.cast());

        if acl.is_null() || IsValidAcl(acl) == 0 {
            return Err(fail("invalid child default DACL"));
        }

        let info = TOKEN_DEFAULT_DACL {
            DefaultDacl: acl,
        };

        check(
            SetTokenInformation(
                token.as_raw_handle(),
                TokenDefaultDacl,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            ),
            "SetTokenInformation(TokenDefaultDacl)",
        )
    }
}

fn prepare(rules: &[(PathBuf, bool)]) -> Result<(OwnedHandle, Vec<File>)> {
    let mut dirs = Vec::new();
    for (p, w) in rules {
        let d = p
            .canonicalize()
            .map_err(|e| fail(format!("resolve {}: {e}", p.display())))?;
        if !d.is_dir() {
            return Err(invalid(format!("expected directory: {}", d.display())));
        }
        if *w {
            // The rule was normalized when approved. Do not silently grant a new junction target.
            let approved = p
                .to_str()
                .ok_or_else(|| invalid("non-Unicode approved directory"))?;
            let actual = d.to_str().ok_or_else(|| invalid("non-Unicode directory"))?;
            let clean = |s: &str| {
                s.trim_start_matches(r"\\?\")
                    .trim_end_matches('\\')
                    .replace('/', "\\")
            };
            if !p.is_absolute() || !clean(approved).eq_ignore_ascii_case(&clean(actual)) {
                return Err(invalid(format!("directory target changed, re-approve: {}", p.display())));
            }
            let drive = match d.components().next() {
                Some(std::path::Component::Prefix(prefix)) => match prefix.kind() {
                    std::path::Prefix::VerbatimDisk(letter) => letter,
                    _ => return Err(invalid("UNC and device paths are not supported")),
                },
                _ => return Err(invalid("missing drive")),
            };
            let root = [u16::from(drive), 58, 92, 0];
            const FIXED: u32 = 3;
            if d.parent().is_none() || unsafe { GetDriveTypeW(root.as_ptr()) } != FIXED {
                return Err(invalid(format!("expected non-root local directory: {}", d.display())));
            }
        }
        dirs.push((d, *w));
    }
    for (dir, w) in &dirs {
        if !w && dirs.iter().any(|(p, write)| *write && dir.starts_with(p)) {
            return Err(invalid(format!("read-only directory covered by writable rule: {}", dir.display())));
        }
    }

    let _lock = SETUP.lock().map_err(|_| fail("sandbox setup lock poisoned"))?;
    let (base, user) = base_token()?;
    if unsafe { IsTokenRestricted(base.as_raw_handle()) } != 0 {
        return Err(fail("parent token is already restricted; nested restriction is unsupported"));
    }
    let mut caps = Vec::new();
    let mut files = Vec::new();
    for (dir, w) in &dirs {
        if !w {
            continue;
        }
        let (file, id) = open_root(dir, READ_CONTROL | WRITE_DAC)?;
        let cap = root_sid(&user, dir, &id)?;
        caps.push(cap);
        files.push(file);
    }
    // Zero restricting SIDs would turn off the second access check.
    if caps.is_empty() {
        // A per-launch restricting SID which is never added to a file DACL.
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
        let mut bytes = [0u8; 16];
        if unsafe {
            BCryptGenRandom(
                null_mut(),
                bytes.as_mut_ptr(),
                16,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } < 0
        {
            return Err(fail("BCryptGenRandom failed"));
        }
        let v = u128::from_le_bytes(bytes);
        caps.push(sid(&format!(
            "S-1-5-21-{}-{}-{}-{}",
            v as u32,
            (v >> 32) as u32,
            (v >> 64) as u32,
            (v >> 96) as u32
        ))?);
    }
    let mut entries: Vec<_> = caps
        .iter()
        .map(|s| SID_AND_ATTRIBUTES {
            Sid: s.0,
            Attributes: 0,
        })
        .collect();

    // 加入当前登录会话 SID，改善受限进程的初始化兼容性
    let logon = logon_group(&base)?;
    let group = unsafe { &*logon.as_ptr().cast::<TOKEN_GROUPS>() };

    entries.push(SID_AND_ATTRIBUTES {
        Sid: group.Groups[0].Sid,
        Attributes: 0,
    });

    // 加入 Everyone SID，保证 Windows 系统组件能够正常初始化
    let world = sid("S-1-1-0")?;
    entries.push(SID_AND_ATTRIBUTES {
        Sid: world.0,
        Attributes: 0,
    });

    let mut token = null_mut();
    unsafe {
        check(
            CreateRestrictedToken(
                base.as_raw_handle(),
                DISABLE_MAX_PRIVILEGE | LUA_TOKEN | WRITE_RESTRICTED,
                0,
                null(),
                0,
                null(),
                entries.len() as u32,
                entries.as_ptr(),
                &mut token,
            ),
            "CreateRestrictedToken",
        )?;
        let h = OwnedHandle::from_raw_handle(token);
        if IsTokenRestricted(token) == 0 {
            return Err(fail("token is not restricted"));
        }
        set_child_default_dacl(&h, group.Groups[0].Sid)?;
        for (((dir, _), file), cap) in dirs.iter().filter(|(_, w)| *w).zip(&files).zip(&caps) {
            ensure_grant(dir, file, cap)?;
        }
        Ok((h, files))
    }
}

// Quote a single native argv element using the Microsoft CRT rules.
fn quote(s: &OsStr, out: &mut Vec<u16>) {
    out.push(34);
    let mut slashes = 0;
    for c in s.encode_wide() {
        if c == 92 {
            slashes += 1;
            continue;
        }
        let n = if c == 34 { 2 * slashes + 1 } else { slashes };
        out.extend(std::iter::repeat_n(92, n));
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n(92, 2 * slashes));
    out.push(34);
}

type LaunchArgs = (Vec<u16>, Vec<u16>, Vec<u16>, Vec<u16>);

fn launch_args(command: &Command) -> Result<LaunchArgs> {
    let cwd = command
        .get_current_dir()
        .map(Path::to_path_buf)
        .unwrap_or(env::current_dir().map_err(io_err)?);
    let mut vars: Vec<_> = env::vars_os().collect();
    for (k, v) in command.get_envs() {
        vars.retain(|(key, _)| !key.eq_ignore_ascii_case(k));
        if let Some(value) = v {
            vars.push((k.to_owned(), value.to_owned()));
        }
    }
    vars.sort_by_cached_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (k, v) in &vars {
        let mut kv = k.clone();
        kv.push("=");
        kv.push(v);
        block.extend(wide(&kv)?);
    }
    block.push(0);
    if block.len() == 1 {
        block.push(0);
    }

    let mut exe = PathBuf::from(command.get_program());
    if exe.as_os_str().is_empty() {
        return Err(invalid("empty program"));
    }
    if exe.extension().is_none() {
        exe.set_extension("exe");
    }
    if !exe.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe")) {
        return Err(invalid("use an .exe interpreter for scripts or batch files"));
    }
    if exe.components().count() == 1 {
        let path = vars
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
            .ok_or_else(|| fail("PATH not found"))?;
        exe = env::split_paths(&path.1)
            .filter(|p| p.is_absolute())
            .map(|d| d.join(&exe))
            .find(|p| p.is_file())
            .ok_or_else(|| fail(format!("program not found on PATH: {}", exe.display())))?;
    } else if !exe.is_absolute() {
        exe = cwd.join(exe);
    }
    let mut line = Vec::new();
    quote(exe.as_os_str(), &mut line);
    if exe
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("cmd.exe"))
    {
        // cmd parses its own /C tail rather than using CRT argv parsing.
        let args: Vec<_> = command.get_args().collect();
        let Some((script, flags)) = args.split_last() else {
            return Err(invalid("expected cmd.exe /C followed by one command string"));
        };
        if !flags.last().is_some_and(|v| v.eq_ignore_ascii_case("/c"))
            || !flags[..flags.len() - 1]
                .iter()
                .all(|v| v.eq_ignore_ascii_case("/d") || v.eq_ignore_ascii_case("/s"))
        {
            return Err(invalid(
                "expected cmd.exe [/D] [/S] /C followed by one command string",
            ));
        }
        line.extend(" /D /S /C \"".encode_utf16());
        line.extend(script.encode_wide());
        line.push(34);
    } else {
        for arg in command.get_args() {
            line.push(32);
            quote(arg, &mut line);
        }
    }
    if line.len() >= 32767 || line.contains(&0) {
        return Err(invalid("invalid or oversized command line"));
    }
    line.push(0);
    Ok((wide(exe.as_os_str())?, line, block, wide(cwd.as_os_str())?))
}

fn inheritable(handle: &impl AsRawHandle) -> Result<OwnedHandle> {
    unsafe {
        let mut copy = null_mut();
        let me = GetCurrentProcess();
        check(
            DuplicateHandle(
                me,
                handle.as_raw_handle(),
                me,
                &mut copy,
                0,
                1,
                DUPLICATE_SAME_ACCESS,
            ),
            "DuplicateHandle",
        )?;
        Ok(OwnedHandle::from_raw_handle(copy))
    }
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.0);
        }
    }
}

fn launch(command: &Command, rules: &[(PathBuf, bool)]) -> Result<Output> {
    let (exe, mut line, env_block, cwd) = launch_args(command)?;
    let (token, _roots) = prepare(rules)?;
    let (stdin, stdin_writer) = io::pipe().map_err(io_err)?;
    drop(stdin_writer);
    let (stdout, out_w) = io::pipe().map_err(io_err)?;
    let (stderr, err_w) = io::pipe().map_err(io_err)?;

    // Assign the job at creation so the child can never run outside the job.
    let (process, job) = unsafe {
        let j = CreateJobObjectW(null(), null());
        if j.is_null() {
            return Err(io_err(io::Error::last_os_error()));
        }
        let job = OwnedHandle::from_raw_handle(j);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(
            SetInformationJobObject(
                j,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            ),
            "SetInformationJobObject",
        )?;

        let input = inheritable(&stdin)?;
        let out = inheritable(&out_w)?;
        let err = inheritable(&err_w)?;
        let handles = [input.as_raw_handle(), out.as_raw_handle(), err.as_raw_handle()];
        let jobs = [j];
        let mut n = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut n);
        if n == 0 {
            return Err(io_err(io::Error::last_os_error()));
        }
        let mut buf = vec![0usize; n.div_ceil(size_of::<usize>())];
        let ptr = buf.as_mut_ptr().cast();
        check(InitializeProcThreadAttributeList(ptr, 2, 0, &mut n), "InitializeProcThreadAttributeList")?;
        let attrs = Attributes(ptr);
        for (key, list) in [
            (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles[..]),
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs[..]),
        ] {
            check(
                UpdateProcThreadAttribute(
                    attrs.0,
                    0,
                    key as usize,
                    list.as_ptr().cast(),
                    size_of_val(list),
                    null_mut(),
                    null(),
                ),
                "UpdateProcThreadAttribute",
            )?;
        }
        let mut si: STARTUPINFOEXW = zeroed();
        let mut desktop = wide(OsStr::new(r"winsta0\default"))?; // 使用受限令牌启动 PowerShell 时，未设置 lpDesktop 可能导致 STATUS_DLL_INIT_FAILED
        si.StartupInfo.lpDesktop = desktop.as_mut_ptr();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        [
            si.StartupInfo.hStdInput,
            si.StartupInfo.hStdOutput,
            si.StartupInfo.hStdError,
        ] = handles;
        si.lpAttributeList = attrs.0;
        let mut pi: PROCESS_INFORMATION = zeroed();
        check(
            CreateProcessAsUserW(
                token.as_raw_handle(),
                exe.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env_block.as_ptr().cast(),
                cwd.as_ptr(),
                &si.StartupInfo,
                &mut pi,
            ),
            "CreateProcessAsUserW",
        )?;
        drop(OwnedHandle::from_raw_handle(pi.hThread));
        (OwnedHandle::from_raw_handle(pi.hProcess), job)
    };
    drop((stdin, out_w, err_w));

    fn reader(mut pipe: io::PipeReader) -> Result<thread::JoinHandle<io::Result<Vec<u8>>>> {
        thread::Builder::new()
            .spawn(move || {
                let mut bytes = Vec::new();
                pipe.read_to_end(&mut bytes)?;
                Ok(bytes)
            })
            .map_err(io_err)
    }
    let out = reader(stdout)?;
    let err = reader(stderr)?;
    let mut code = 0;
    unsafe {
        if WaitForSingleObject(process.as_raw_handle(), INFINITE) != WAIT_OBJECT_0 {
            return Err(io_err(io::Error::last_os_error()));
        }
        check(GetExitCodeProcess(process.as_raw_handle(), &mut code), "GetExitCodeProcess")?;
    }
    // Stop background descendants before waiting for the last pipe handle.
    drop(job);
    let collect = |h: thread::JoinHandle<io::Result<Vec<u8>>>| {
        h.join()
            .map_err(|_| fail("pipe reader panicked"))?
            .map_err(io_err)
    };
    Ok(Output {
        status: ExitStatus::from_raw(code),
        stdout: collect(out)?,
        stderr: collect(err)?,
    })
}

pub(super) fn run_output(command: &Command, rules: &[(PathBuf, bool)], invocation: &str) -> Result<Output> {
    launch(command, rules).map_err(|e| match e {
        MyError::CommandError { info } => fail(format!("sandbox ({invocation}): {info}")),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn powershell(code: &str) -> Command {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", code]);
        c
    }

    #[test]
    fn args_and_env() {
        let mut c = Command::new(r"C:\Program Files\python.exe");
        c.args(["", "x y", "a\"b", "t\\"]).env("CHATSONG_TEST_ENV", "a=b");
        let (_, line, block, _) = launch_args(&c).unwrap();
        let cmdline = String::from_utf16(&line[..line.len() - 1]).unwrap();
        assert_eq!(cmdline, r#""C:\Program Files\python.exe" "" "x y" "a\"b" "t\\""#);
        assert!(String::from_utf16_lossy(&block).contains("CHATSONG_TEST_ENV=a=b\0"));
        assert!(block.ends_with(&[0, 0]));
        let mut c = Command::new(r"C:\Windows\System32\cmd.exe");
        c.args(["/c", "echo hello world"]);
        let (_, line, _, _) = launch_args(&c).unwrap();
        assert!(String::from_utf16_lossy(&line).ends_with(" /D /S /C \"echo hello world\"\0"));
    }
    #[test]
    fn nested_or_unrestricted() {
        let (base, _) = base_token().unwrap();
        if unsafe { IsTokenRestricted(base.as_raw_handle()) } != 0 {
            assert!(
                matches!(prepare(&[]),Err(MyError::CommandError{info}) if info.contains("already restricted"))
            );
        } else {
            let (restricted, _) = prepare(&[]).unwrap();
            assert_ne!(unsafe { IsTokenRestricted(restricted.as_raw_handle()) }, 0);
        }
    }
    #[test]
    #[ignore]
    fn no_grants() {
        let mut c = Command::new("whoami.exe");
        c.arg("/user");
        let out = launch(&c, &[]).unwrap();
        eprintln!(
            "exit: {:?} bytes: {} stderr: {:?}",
            out.status,
            out.stdout.len(),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success());
        assert!(!out.stdout.is_empty());
    }
    #[test]
    fn identity() {
        let dir = std::env::current_dir().unwrap().canonicalize().unwrap();
        let (_h, id) = open_root(&dir, READ_CONTROL).unwrap();
        let (parent, u) = base_token().unwrap();
        eprintln!("parent_is_restricted={}", unsafe {
            IsTokenRestricted(parent.as_raw_handle())
        });
        let a = root_sid(&u, &dir, &id).unwrap();
        let same = root_sid(&u, &dir, &id).unwrap();
        let other = root_sid(&u, &dir.join("other"), &id).unwrap();
        unsafe {
            assert_ne!(EqualSid(a.0, same.0), 0);
            assert_eq!(EqualSid(a.0, other.0), 0);
        }
        assert!(prepare(&[(dir.clone(), true), (dir.clone(), false)]).is_err());
        assert!(prepare(&[(dir.join("missing"), true)]).is_err());
    }
    #[test]
    #[ignore]
    fn smoke() {
        let root = std::env::temp_dir().join(format!(
            "ue-probe-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let a = root.join("A space");
        let b = root.join("B");
        let other = root.join("other");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::create_dir(&other).unwrap();
        fs::create_dir(a.join("sub")).unwrap();
        fs::write(other.join("host.txt"), "host").unwrap();
        fs::write(a.join("existing.txt"), "old").unwrap();
        eprintln!("Test directory: {}", root.display());
        let rules = [(a.clone(), true), (b.clone(), false)];
        let mut c = powershell(
            r#"$ErrorActionPreference='Stop'; [Console]::Write($env:CS_CHECK); [Console]::Error.Write('err'); [IO.File]::WriteAllText('A space\ok.txt','ok'); [IO.File]::WriteAllText('A space\existing.txt','new')"#,
        );
        c.current_dir(&root).env("CS_CHECK", "ok");
        let out = launch(&c, &rules).unwrap();
        eprintln!("first result: {out:?}");
        assert!(out.status.success());
        assert_eq!(out.stdout, b"ok");
        assert_eq!(out.stderr, b"err");
        assert_eq!(fs::read(a.join("ok.txt")).unwrap(), b"ok");
        assert_eq!(fs::read(a.join("existing.txt")).unwrap(), b"new");
        let run = |s: &str, r: &[(PathBuf, bool)]| {
            let mut cmd = powershell(&format!("$ErrorActionPreference='Stop'; {s}"));
            cmd.current_dir(&root);
            launch(&cmd, r).unwrap()
        };
        let out = run("[Console]::Write([IO.File]::ReadAllText('other\\host.txt'))", &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"host");
        let out = run("[IO.File]::WriteAllText('A space\\sub\\deep.txt','ok')", &rules);
        assert!(out.status.success(), "{out:?}");
        let both = [(a.clone(), true), (b.clone(), true)];
        let out = run(
            "[IO.File]::WriteAllText('A space\\a2.txt','ok'); [IO.File]::WriteAllText('B\\b2.txt','ok')",
            &both,
        );
        assert!(out.status.success(), "{out:?}");
        for path in ["B\\no.txt", "other\\no.txt"] {
            let out = run(&format!("[IO.File]::WriteAllText('{path}','bad')"), &rules);
            assert!(!out.status.success(), "{out:?}");
            assert!(!root.join(path).exists());
        }
        let rules_b = [(b.clone(), true)];
        let out = run("[IO.File]::WriteAllText('B\\new.txt','ok')", &rules_b);
        assert!(out.status.success(), "{out:?}");
        for r in [&rules_b[..], &[][..]] {
            let out = run("[IO.File]::WriteAllText('A space\\stale.txt','bad')", r);
            assert!(!out.status.success(), "{out:?}");
            assert!(!a.join("stale.txt").exists());
        }
        assert!(prepare(&[(root.clone(), true), (a.clone(), false)]).is_err());
        assert!(prepare(&[(root.join("nonexistent"), true)]).is_err());
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/c", "echo child>other\\child-denied.txt"])
            .current_dir(&root);
        let out = launch(&cmd, &rules).unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(!other.join("child-denied.txt").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
