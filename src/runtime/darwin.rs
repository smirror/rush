//! macOS の単独・標準入出力継承の前面コマンド専用。
//! fork + pre_exec の代わりに、端末を渡すまで実行を開始しない子を作る。
use nix::{
    libc,
    sys::{
        signal::{Signal, kill},
        wait::waitpid,
    },
    unistd::Pid,
};
use std::{ffi::CString, io, os::unix::ffi::OsStrExt, process::Command, ptr};

fn checked(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

fn pointers(strings: &[CString]) -> Vec<*mut libc::c_char> {
    strings
        .iter()
        .map(|s| s.as_ptr().cast_mut())
        .chain(std::iter::once(ptr::null_mut()))
        .collect()
}

pub fn suspended(command: &Command, give: impl FnOnce(Pid) -> io::Result<()>) -> io::Result<Pid> {
    let args = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|s| CString::new(s.as_bytes()))
        .collect::<Result<Vec<_>, _>>()?;
    let env = std::env::vars_os()
        .map(|(mut k, v)| {
            k.push("=");
            k.push(v);
            CString::new(k.as_bytes())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let argv = pointers(&args);
    let envp = pointers(&env);
    let mut pid = 0;
    // SAFETY: argv/envp の各領域は呼び出し中保持し、配列は NULL 終端。
    // attr は初期化成功時だけ使い、設定・起動の失敗時にも破棄する。
    unsafe {
        let mut attr = ptr::null_mut();
        checked(libc::posix_spawnattr_init(&mut attr))?;
        let flags = libc::POSIX_SPAWN_START_SUSPENDED
            | libc::POSIX_SPAWN_SETPGROUP
            | libc::POSIX_SPAWN_SETSIGDEF;
        let mut defaults = 0;
        libc::sigemptyset(&mut defaults);
        libc::sigaddset(&mut defaults, libc::SIGPIPE);
        libc::sigaddset(&mut defaults, libc::SIGTTOU);
        let result = checked(libc::posix_spawnattr_setflags(&mut attr, flags as i16))
            .and_then(|_| checked(libc::posix_spawnattr_setpgroup(&mut attr, 0)))
            .and_then(|_| checked(libc::posix_spawnattr_setsigdefault(&mut attr, &defaults)))
            .and_then(|_| {
                checked(libc::posix_spawnp(
                    &mut pid,
                    argv[0],
                    ptr::null(),
                    &attr,
                    argv.as_ptr(),
                    envp.as_ptr(),
                ))
            });
        libc::posix_spawnattr_destroy(&mut attr);
        result?;
    }
    let pid = Pid::from_raw(pid);
    if let Err(error) = give(pid).and_then(|_| kill(pid, Signal::SIGCONT).map_err(io::Error::from))
    {
        let _ = kill(pid, Signal::SIGKILL);
        while waitpid(pid, None) == Err(nix::Error::EINTR) {}
        return Err(error);
    }
    Ok(pid)
}
