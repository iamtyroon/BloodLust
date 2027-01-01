//! Subprocess isolation, private config files, and process-tree termination for `yt-dlp`.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};

use bloodlust_link::protocol::{Network, Request, TroubleKind};

use crate::http::{Address, is_harmless};
use crate::trouble::{Result, trouble};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Permission-restricted temporary config/cookie/netrc files cleaned up on drop.
pub(super) struct SessionFiles {
    dir: PathBuf,
    config: PathBuf,
}

impl SessionFiles {
    pub(super) fn create(
        request: &Request,
        network: &Network,
        proxy_url: &str,
        data_dir: Option<&Path>,
    ) -> Result<Self> {
        let base = data_dir.map_or_else(env::temp_dir, |dir| dir.join("tmp"));
        fs::create_dir_all(&base).map_err(|err| {
            trouble(
                TroubleKind::Disk,
                format!("cannot prepare media temp dir: {err}"),
            )
        })?;
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("bloodlust-media-{}-{seq}", std::process::id()));
        create_private_dir(&dir)?;

        let origin = Address::parse(&request.url).ok();
        let mut lines = Vec::new();
        lines.push(format!("--proxy {}", quote_arg(proxy_url)));
        if network.patience > 0 {
            lines.push(format!("--socket-timeout {}", network.patience));
        }
        if network.trust_all {
            lines.push("--no-check-certificates".to_owned());
        }

        let user_agent = request
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("user-agent"))
            .map(|h| h.value.as_str())
            .filter(|v| !v.is_empty())
            .or_else(|| (!request.user_agent.is_empty()).then_some(request.user_agent.as_str()))
            .or_else(|| (!network.user_agent.is_empty()).then_some(network.user_agent.as_str()));
        if let Some(ua) = user_agent
            && !ua.contains(['\r', '\n', '\0'])
        {
            lines.push(format!("--user-agent {}", quote_arg(ua)));
        }

        if let Ok(page) = Address::parse(&request.referrer)
            && let Some(ref dest) = origin
            && (dest.https() || !page.https())
        {
            let scheme = if page.https() { "https" } else { "http" };
            let path = if page.origin() == dest.origin() {
                page.target()
            } else {
                "/".to_owned()
            };
            let referer = format!("{scheme}://{}{path}", page.authority());
            if !referer.contains(['\r', '\n', '\0']) {
                lines.push(format!("--referer {}", quote_arg(&referer)));
            }
        }

        // Only harmless headers may be passed globally to yt-dlp. Secret/custom headers
        // are never passed via --add-header so they cannot leak to third-party hosts (CWE-201).
        for header in &request.headers {
            if header.name.contains(['\r', '\n', '\0'])
                || header.value.contains(['\r', '\n', '\0'])
                || header.name.eq_ignore_ascii_case("user-agent")
                || header.name.eq_ignore_ascii_case("referer")
            {
                continue;
            }
            if is_harmless(&header.name) {
                let pair = format!("{}:{}", header.name, header.value);
                lines.push(format!("--add-header {}", quote_arg(&pair)));
            }
        }

        // For HTTPS requests, pass host-scoped Cookie and Basic auth credentials through
        // private files so yt-dlp restricts them to the owning host and never puts them in argv.
        if let Some(ref orig) = origin
            && orig.https()
        {
            if let Some(cookies_text) = build_host_cookies(orig, request) {
                let cookies_path = dir.join("cookies.txt");
                write_private_file(&cookies_path, cookies_text.as_bytes())?;
                lines.push(format!(
                    "--cookies {}",
                    quote_arg(&cookies_path.to_string_lossy())
                ));
            }
            if !request.user.is_empty() && !request.user.contains(['\r', '\n', '\0']) {
                let netrc_path = dir.join("netrc");
                let netrc = format!(
                    "machine {} login {} password {}\n",
                    orig.host(),
                    request.user.replace(['\r', '\n', ' '], ""),
                    request.password.replace(['\r', '\n'], ""),
                );
                write_private_file(&netrc_path, netrc.as_bytes())?;
                lines.push(format!(
                    "--netrc-location {}",
                    quote_arg(&netrc_path.to_string_lossy())
                ));
            }
        }

        let config = dir.join("yt-dlp.conf");
        let content = format!("{}\n", lines.join("\n"));
        write_private_file(&config, content.as_bytes())?;

        Ok(Self { dir, config })
    }

    pub(super) fn config_path(&self) -> &Path {
        &self.config
    }
}

impl Drop for SessionFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn quote_arg(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn build_host_cookies(origin: &Address, request: &Request) -> Option<String> {
    let mut lines = Vec::new();
    let secure = if origin.https() { "TRUE" } else { "FALSE" };
    for header in &request.headers {
        if !header.name.eq_ignore_ascii_case("cookie") {
            continue;
        }
        for pair in header.value.split(';') {
            let trimmed = pair.trim();
            if let Some((name, val)) = trimmed.split_once('=') {
                let name = name.trim();
                let val = val.trim();
                if !name.is_empty()
                    && !name.contains(['\t', '\r', '\n'])
                    && !val.contains(['\t', '\r', '\n'])
                {
                    lines.push(format!(
                        "{}\tFALSE\t/\t{secure}\t0\t{name}\t{val}",
                        origin.host()
                    ));
                }
            }
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(format!(
            "# Netscape HTTP Cookie File\n{}\n",
            lines.join("\n")
        ))
    }
}

fn create_private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|err| trouble(TroubleKind::Disk, format!("cannot create temp dir: {err}")))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)
            .map_err(|err| trouble(TroubleKind::Disk, format!("cannot create temp dir: {err}")))
    }
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|err| {
        trouble(
            TroubleKind::Disk,
            format!("cannot write media config: {err}"),
        )
    })?;
    file.write_all(bytes).map_err(|err| {
        trouble(
            TroubleKind::Disk,
            format!("cannot write media config: {err}"),
        )
    })
}

pub(super) fn configure_child(command: &mut Command) {
    // Prevent ambient proxy env vars from bypassing BloodLust's loopback proxy.
    for var in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        command.env_remove(var);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
}

/// Platform handle that terminates the full spawned process tree (`yt-dlp`, `PyInstaller` child, `ffmpeg`).
pub(super) struct ProcessKiller {
    #[cfg(windows)]
    job: Option<JobHandle>,
    #[cfg(unix)]
    pgid: libc::pid_t,
}

#[cfg(windows)]
struct JobHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Windows job object handles can be terminated and closed from any thread"
)]
unsafe impl Send for JobHandle {}

#[cfg(windows)]
impl Drop for JobHandle {
    fn drop(&mut self) {
        #[expect(unsafe_code, reason = "std does not wrap Windows job object handles")]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

impl ProcessKiller {
    #[cfg(windows)]
    pub(super) fn attach(child: &Child) -> Self {
        use std::mem::{size_of, zeroed};
        use std::os::windows::io::AsRawHandle;
        use std::ptr;

        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        #[expect(
            unsafe_code,
            reason = "std cannot assign spawned child processes to a Windows job object"
        )]
        let job = unsafe {
            let handle = CreateJobObjectW(ptr::null(), ptr::null());
            if handle.is_null() {
                None
            } else {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let info_len =
                    u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
                let ok_set = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    info_len,
                ) != 0;
                let ok_assign =
                    ok_set && AssignProcessToJobObject(handle, child.as_raw_handle()) != 0;
                if ok_assign {
                    Some(JobHandle(handle))
                } else {
                    CloseHandle(handle);
                    None
                }
            }
        };
        Self { job }
    }

    #[cfg(unix)]
    pub(super) fn attach(child: &Child) -> Self {
        Self {
            pgid: libc::pid_t::try_from(child.id()).unwrap_or(0),
        }
    }

    #[cfg(not(any(windows, unix)))]
    pub(super) fn attach(_child: &Child) -> Self {
        Self {}
    }

    pub(super) fn kill_tree(&self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            #[expect(
                unsafe_code,
                reason = "std cannot terminate an entire Windows job object"
            )]
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(job.0, 1);
            }
        }
        #[cfg(unix)]
        if self.pgid > 0 {
            #[expect(unsafe_code, reason = "std cannot signal an entire Unix process group")]
            unsafe {
                libc::kill(-self.pgid, libc::SIGKILL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bloodlust_link::protocol::{Header, Proxy, ProxyMode};

    use super::*;

    #[test]
    fn session_config_excludes_secret_headers_from_global_add_header() -> Result<()> {
        let request = Request {
            url: "https://example.com/watch?v=1".to_owned(),
            headers: vec![
                Header {
                    name: "Authorization".to_owned(),
                    value: "Bearer super-secret".to_owned(),
                },
                Header {
                    name: "Cookie".to_owned(),
                    value: "sid=abc123".to_owned(),
                },
                Header {
                    name: "Accept-Language".to_owned(),
                    value: "en-US".to_owned(),
                },
            ],
            user_agent: "TestAgent/1.0".to_owned(),
            referrer: "https://example.com/".to_owned(),
            user: "alice".to_owned(),
            password: "secret-password".to_owned(),
            same_as: String::new(),
        };
        let network = Network {
            user_agent: String::new(),
            proxy: Proxy {
                mode: ProxyMode::None,
                ..Proxy::default()
            },
            patience: 15,
            trust_all: false,
        };
        let session =
            SessionFiles::create(&request, &network, "http://bl:tok@127.0.0.1:9999", None)?;
        let conf = fs::read_to_string(session.config_path())
            .map_err(|err| trouble(TroubleKind::Disk, err.to_string()))?;
        assert!(!conf.contains("super-secret"));
        assert!(!conf.contains("secret-password"));
        assert!(!conf.contains("sid=abc123"));
        assert!(conf.contains("--add-header 'Accept-Language:en-US'"));
        assert!(conf.contains("--cookies "));
        assert!(conf.contains("--netrc-location "));
        assert!(conf.contains("--socket-timeout 15"));
        Ok(())
    }
}
