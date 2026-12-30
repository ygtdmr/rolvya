//! Keeps the code under verification away from the verifier's own authority.
//!
//! Verification commands run project code inside the verifier's task, as the same
//! user. That task has a role, and the role can read the signing key of the report.
//! The address of the role's credentials is readable in the environment of the
//! container's init process. So the verifier closes its own memory to other
//! processes, and every command starts through [`dispatch`], which takes away
//! sockets and access to other processes first. Both restrictions survive `exec`
//! and cannot be undone. This is no sandbox for files, processor or memory.
use super::client::ClientError;
use std::{
    ffi::OsString,
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
};

const CONFINED: &str = "--confined";
const PROBE: &str = "--confined-probe";
/// The command could not be confined or started.
const NOT_STARTED: u8 = 126;

/// Proof that commands of this process start confined.
pub(in crate::controller_keys) struct Confinement {
    /// This program; only a test fixture has none.
    program: Option<PathBuf>,
}
impl Confinement {
    /// Must run before the process reads any secret. The program must hand its
    /// arguments to [`dispatch`].
    pub(in crate::controller_keys::worker_auth) fn establish() -> Result<Self, ClientError> {
        let unavailable = |_| ClientError::Rejected(super::wire::ErrorCode::Unavailable);
        rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
            .map_err(|_| ClientError::Rejected(super::wire::ErrorCode::Unavailable))?;
        let program = std::env::current_exe().map_err(unavailable)?;
        let confinement = Self {
            program: Some(program.clone()),
        };
        // Try the real way once: a kernel or runtime without it stops the verifier.
        let status = confinement
            .command(&[program.into_os_string(), PROBE.into()])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(unavailable)?;
        if !status.success() {
            return Err(ClientError::Rejected(super::wire::ErrorCode::Unavailable));
        }
        Ok(confinement)
    }
    /// Runs commands directly. Test fixtures have no program that could confine them.
    #[cfg(test)]
    pub(in crate::controller_keys) fn fixture() -> Self {
        Self { program: None }
    }
    pub(super) fn command<S: AsRef<std::ffi::OsStr>>(&self, argv: &[S]) -> Command {
        match &self.program {
            Some(program) => {
                let mut command = Command::new(program);
                command.arg(CONFINED).args(argv);
                command
            }
            None => {
                let mut command = Command::new(&argv[0]);
                command.args(&argv[1..]);
                command
            }
        }
    }
}

/// The part of a verifier program that starts one confined command. `None` means
/// that the arguments ask for something else.
pub fn dispatch(args: &[OsString]) -> Option<ExitCode> {
    match args {
        [mode, argv @ ..] if mode == CONFINED && !argv.is_empty() => {
            // Nobody reads a reason here: a command that did not start has failed.
            Some(start(argv).unwrap_or(ExitCode::from(NOT_STARTED)))
        }
        [mode] if mode == PROBE => Some(if probe() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }),
        _ => None,
    }
}
#[cfg(target_os = "linux")]
fn start(argv: &[OsString]) -> Option<ExitCode> {
    use std::os::unix::process::CommandExt as _;
    // The filter binds this thread; `exec` ends all others.
    seccompiler::apply_filter(&filter()?).ok()?;
    let _failed = Command::new(&argv[0]).args(&argv[1..]).exec();
    None
}
#[cfg(not(target_os = "linux"))]
fn start(_: &[OsString]) -> Option<ExitCode> {
    None
}
/// Refuses, with an error the command can handle, every socket that is not local to
/// the container and every way into another process.
#[cfg(target_os = "linux")]
fn filter() -> Option<seccompiler::BpfProgram> {
    use seccompiler::{
        SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule,
    };
    let not_local = SeccompRule::new(vec![
        SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Ne,
            libc::AF_UNIX as u64,
        )
        .ok()?,
    ])
    .ok()?;
    let mut rules = std::collections::BTreeMap::from([(libc::SYS_socket, vec![not_local.clone()])]);
    for call in [
        // Can open sockets without the call above.
        libc::SYS_io_uring_setup,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
    ] {
        rules.insert(call, vec![]);
    }
    #[cfg(target_arch = "x86_64")]
    {
        // The same calls through the x32 interface, which has the same architecture.
        const X32: i64 = 0x4000_0000;
        for call in [
            libc::SYS_io_uring_setup,
            libc::SYS_pidfd_getfd,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            521, // ptrace
            539, // process_vm_readv
            540, // process_vm_writev
        ] {
            rules.insert(X32 | call, vec![]);
        }
        rules.insert(X32 | libc::SYS_socket, vec![not_local]);
    }
    SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        std::env::consts::ARCH.try_into().ok()?,
    )
    .ok()?
    .try_into()
    .ok()
}
/// Runs confined, as a child of the verifier: neither the network nor the verifier's
/// environment may be reachable.
fn probe() -> bool {
    let refused = |e: Option<std::io::Error>| {
        e.is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
    };
    let verifier = format!("/proc/{}/environ", std::os::unix::process::parent_id());
    refused(std::net::TcpListener::bind("127.0.0.1:0").err())
        && refused(std::net::UdpSocket::bind("[::1]:0").err())
        && refused(std::fs::read(verifier).err())
}
