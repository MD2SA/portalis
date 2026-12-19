use std::ffi::CStr;
use std::io::BufReader;

const INITIAL_PASSWD_BUFFER: usize = 1024;
const MAX_PASSWD_BUFFER: usize = 1024 * 1024;

fn username_for_uid(uid: u32) -> Option<String> {
    let mut buffer_size = INITIAL_PASSWD_BUFFER;
    loop {
        // SAFETY: zeroed passwd is a valid initial value for getpwuid_r.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buffer = vec![0 as libc::c_char; buffer_size];
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: entry, buffer and result are valid for the duration of the
        // call; getpwuid_r writes only into them.
        let code = unsafe {
            libc::getpwuid_r(
                uid as libc::uid_t,
                &mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut result,
            )
        };
        if code == libc::ERANGE && buffer_size < MAX_PASSWD_BUFFER {
            buffer_size *= 2;
            continue;
        }
        if code != 0 || result.is_null() || entry.pw_name.is_null() {
            return None;
        }
        // SAFETY: pw_name points into `buffer`, which is still alive here.
        let name = unsafe { CStr::from_ptr(entry.pw_name) }.to_str().ok()?;
        return Some(name.to_string());
    }
}

fn main() {
    // SAFETY: umask has no preconditions.
    unsafe {
        libc::umask(0o077);
    }
    portalis_helper::reset_signals_to_default();
    portalis_helper::unblock_all_signals();

    // pkexec (polkit 128) sets PR_SET_PDEATHSIG to SIGTERM; clear it so gpclient
    // is not orphaned when the app exits. Stdin EOF and the control loop govern lifecycle.
    // SAFETY: PR_SET_PDEATHSIG with signal 0 only clears the inherited signal.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, 0);
        // A hangup must not kill the helper; children reset SIGHUP to SIG_DFL before exec.
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }

    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("portalis-helper: must be run as root");
        std::process::exit(1);
    }

    let Some(uid) = std::env::var("PKEXEC_UID")
        .ok()
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u32>().ok())
    else {
        eprintln!("portalis-helper: PKEXEC_UID is missing or invalid");
        std::process::exit(1);
    };

    let Some(username) = username_for_uid(uid) else {
        eprintln!("portalis-helper: cannot resolve invoking user");
        std::process::exit(1);
    };

    let mut args = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(argument) => args.push(argument),
            Err(_) => {
                eprintln!("usage: portalis-helper <check|disconnect|connect>");
                std::process::exit(2);
            }
        }
    }

    let stdin = BufReader::new(std::io::stdin());
    let code = portalis_helper::run(&args, stdin, uid, &username);
    std::process::exit(code);
}
