//! Find, start and stop the managed local server through its own controller.
//! Private values travel only through the child's standard input.

use crate::{Api, Failure, Host, Outbox, SecretStore, failure::ServiceProblem, outbox::hex};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use lil_code_client::Client;
use lil_code_protocol::{Empty, methods::CLIENT_CURRENT};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
use zeroize::Zeroizing;

/// The `lil-code` executable this app was built with.
#[derive(Clone, Debug)]
pub struct Helper(pub PathBuf);

impl Helper {
    fn check(&self) -> Result<(), Failure> {
        let meta = std::fs::metadata(&self.0).map_err(|_| ServiceProblem::Helper)?;
        let owned = meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw();
        if !self.0.is_absolute()
            || !meta.is_file()
            || meta.mode() & 0o111 == 0
            || meta.mode() & 0o022 != 0
            || !owned
        {
            return Err(ServiceProblem::Helper.into());
        }
        Ok(())
    }

    pub(crate) async fn invoke(
        &self,
        args: &[&str],
        input: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, Failure> {
        self.check()?;
        let mut child = Command::new(&self.0)
            .arg("service")
            .args(args)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| ServiceProblem::Helper)?;
        let (Some(mut stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(ServiceProblem::Helper.into());
        };
        let work = async {
            let send = async {
                // A rejected command may close its input early.
                let sent = stdin.write_all(input).await.is_ok();
                drop(stdin);
                sent
            };
            let (mut output, mut diagnostic) = (Zeroizing::new(vec![]), Zeroizing::new(vec![]));
            let mut stdout = stdout.take(64 << 20);
            let mut stderr = stderr.take(64 << 10);
            let (sent, read, _, status) = tokio::join!(
                send,
                stdout.read_to_end(&mut output),
                stderr.read_to_end(&mut diagnostic),
                child.wait()
            );
            if !status.map_err(|_| Failure::Unconfirmed)?.success() {
                return Err(rejection(&String::from_utf8_lossy(&diagnostic)));
            }
            if !sent || read.is_err() {
                return Err(Failure::Unreadable);
            }
            Ok(output)
        };
        tokio::time::timeout(Duration::from_secs(75), work)
            .await
            .map_err(|_| Failure::Unconfirmed)?
    }
}

/// Recognize the CLI's own error forms and discard everything else.
fn rejection(diagnostic: &str) -> Failure {
    let line = diagnostic.lines().next().unwrap_or_default();
    if let Some(rest) = line.strip_prefix("Error: HTTP ")
        && let Some((head, message)) = rest.split_once(" — ")
        && let Some((status, code)) = head.split_once(' ')
        && let Ok(status) = status.parse()
        && !code.contains(' ')
    {
        return Failure::Rejected {
            status,
            code: code.into(),
            message: message.into(),
        };
    }
    let has = |text: &str| diagnostic.contains(text);
    if has("Service busy") {
        ServiceProblem::Busy.into()
    } else if has("authentication failed") || has("lacks thread read access") {
        ServiceProblem::Denied.into()
    } else if has("instance changed") || has("Unexpected server identity") {
        ServiceProblem::Changed.into()
    } else if has("different launch options") {
        ServiceProblem::Configuration.into()
    } else if has("Incompatible") || has("Missing required thread methods") {
        ServiceProblem::Incompatible.into()
    } else if has("Profile in use") {
        ServiceProblem::Occupied.into()
    } else if has("No running managed instance")
        || has("No managed service")
        || has("Service unavailable")
    {
        Failure::Offline
    } else {
        Failure::Unconfirmed
    }
}

/// Explicit provider choices. The server refuses to reuse an instance that
/// was started with different ones.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launch {
    pub codex: Option<PathBuf>,
    pub claude: Option<PathBuf>,
    pub opencode: Option<PathBuf>,
    pub gemini: Option<PathBuf>,
    pub antigravity: Option<PathBuf>,
    pub gh: Option<PathBuf>,
    pub provider_network: bool,
    /// Address for paired devices, a specific private one such as `10.0.0.5:4433`.
    pub peer_bind: Option<String>,
}

impl Launch {
    fn arguments(&self) -> Result<Vec<String>, Failure> {
        let mut flags = vec![];
        for (name, path) in [
            ("--claude", &self.claude),
            ("--codex", &self.codex),
            ("--opencode", &self.opencode),
            ("--gemini", &self.gemini),
            ("--antigravity", &self.antigravity),
            ("--gh", &self.gh),
        ] {
            let Some(path) = path else { continue };
            let path = path.to_str().filter(|p| p.starts_with('/'));
            let path =
                path.ok_or_else(|| Failure::Invalid("Choose a full path for each tool.".into()))?;
            flags.extend([name.into(), path.into()]);
        }
        if self.provider_network {
            flags.push("--provider-network".into());
        }
        if let Some(address) = &self.peer_bind {
            flags.extend(["--peer-bind".into(), address.clone()]);
        }
        Ok(flags)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub url: String,
    pub device_id: String,
    pub instance_id: String,
    /// This app started this run, now or earlier.
    pub ours: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceState {
    Vacant,
    Stale,
    Starting,
    Occupied,
    Ready(Endpoint),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    state: String,
    instance_id: Option<String>,
    device_id: Option<String>,
    url: Option<String>,
    version: Option<u64>,
    started: Option<bool>,
}

impl Report {
    fn read(bytes: &[u8]) -> Result<Self, Failure> {
        serde_json::from_slice(bytes).map_err(|_| Failure::Unreadable)
    }

    fn endpoint(self) -> Result<Endpoint, Failure> {
        let (Some(url), Some(device_id), Some(instance_id), Some(version)) =
            (self.url, self.device_id, self.instance_id, self.version)
        else {
            return Err(Failure::Unreadable);
        };
        if version != 1 {
            return Err(Failure::Unsupported(version));
        }
        Ok(Endpoint {
            url,
            device_id,
            instance_id,
            ours: self.started.unwrap_or(false),
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Credentials {
    control_key: Zeroizing<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    passphrase: Option<Zeroizing<String>>,
}

#[derive(Serialize, Deserialize)]
struct Registration {
    device_id: String,
    launched_instance: Option<String>,
}

/// One private server profile and the credentials that control it.
#[derive(Clone)]
pub struct Profile {
    pub path: PathBuf,
    pub helper: Helper,
    secrets: Arc<dyn SecretStore>,
}

impl Profile {
    pub fn new(path: PathBuf, helper: Helper, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            path,
            helper,
            secrets,
        }
    }

    fn arg(&self) -> Result<&str, Failure> {
        let path = self
            .path
            .to_str()
            .filter(|p| p.starts_with('/') && p.len() > 1);
        path.ok_or_else(|| Failure::Invalid("Use a full path for the server profile.".into()))
    }

    fn key(&self) -> String {
        hex(&self.path.to_string_lossy())
    }

    fn registration(&self) -> Result<Option<Registration>, Failure> {
        let Some(bytes) = self.secrets.load(&format!("device-{}", self.key()))? else {
            return Ok(None);
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| ServiceProblem::Credentials.into())
    }

    /// Create credentials only for a profile that has never existed. A saved
    /// passphrase must not recreate a deleted profile, and a missing one
    /// must not take over existing data.
    fn credentials(&self, vacant: bool) -> Result<Credentials, Failure> {
        let populated =
            std::fs::read_dir(&self.path).is_ok_and(|mut entries| entries.next().is_some());
        let known = self.registration()?.is_some();
        if vacant && known && !populated {
            return Err(ServiceProblem::Changed.into());
        }
        if let Some(bytes) = self.secrets.load(&self.key())? {
            return serde_json::from_slice(&bytes).map_err(|_| ServiceProblem::Credentials.into());
        }
        if !vacant || known || populated {
            return Err(ServiceProblem::Credentials.into());
        }
        let fresh = Credentials {
            control_key: secret()?,
            passphrase: Some(secret()?),
        };
        let bytes =
            Zeroizing::new(serde_json::to_vec(&fresh).map_err(|_| ServiceProblem::Credentials)?);
        self.secrets.save(&self.key(), &bytes)?;
        Ok(fresh)
    }

    pub(crate) fn control_line(&self) -> Result<Zeroizing<Vec<u8>>, Failure> {
        let Credentials { control_key, .. } = self.credentials(false)?;
        line(&Credentials {
            control_key,
            passphrase: None,
        })
    }

    /// Look without starting or changing anything.
    pub async fn discover(&self) -> Result<ServiceState, Failure> {
        let output = self
            .helper
            .invoke(&["discover", "--profile", self.arg()?], b"")
            .await?;
        let report = Report::read(&output)?;
        Ok(match report.state.as_str() {
            "vacant" => ServiceState::Vacant,
            "stale" => ServiceState::Stale,
            "starting" => ServiceState::Starting,
            "occupied" => ServiceState::Occupied,
            "ready" => {
                let endpoint = report.endpoint()?;
                if self
                    .registration()?
                    .is_some_and(|known| known.device_id != endpoint.device_id)
                {
                    return Err(ServiceProblem::Changed.into());
                }
                ServiceState::Ready(endpoint)
            }
            _ => return Err(Failure::Unreadable),
        })
    }

    /// [`Self::discover`], looking again for up to five seconds while the
    /// server is coming up or going away. Both read as starting.
    pub async fn discover_settled(&self) -> Result<ServiceState, Failure> {
        for _ in 0..50 {
            let state = self.discover().await?;
            if state != ServiceState::Starting {
                return Ok(state);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.discover().await
    }

    /// Whether exactly this instance is still the one running. Anyone on this
    /// computer can take over a port once its server is gone.
    pub(crate) async fn running(&self, endpoint: &Endpoint) -> Result<bool, Failure> {
        Ok(match self.discover().await? {
            ServiceState::Ready(now) => {
                now.instance_id == endpoint.instance_id && now.url == endpoint.url
            }
            _ => false,
        })
    }

    /// Reuse the running instance or start one.
    pub async fn ensure(&self, launch: &Launch) -> Result<Endpoint, Failure> {
        let observed = self.discover().await?;
        let vacant = match &observed {
            ServiceState::Occupied => return Err(ServiceProblem::Occupied.into()),
            ServiceState::Vacant | ServiceState::Stale => true,
            ServiceState::Ready(_) | ServiceState::Starting => false,
        };
        let mut credentials = self.credentials(observed == ServiceState::Vacant)?;
        if !vacant {
            credentials.passphrase = None;
        }
        let flags = launch.arguments()?;
        if vacant {
            // The server goes on starting even when nobody hears of it, because
            // the person cancelled or it took too long. It's still ours then.
            self.secrets.save(&self.launching(), b"true")?;
        }
        let mut args = vec!["ensure", "--profile", self.arg()?];
        args.extend(flags.iter().map(String::as_str));
        let output = self.helper.invoke(&args, &line(&credentials)?).await?;
        let mut endpoint = Report::read(&output)?.endpoint()?;
        if let ServiceState::Ready(before) = &observed
            && before.instance_id != endpoint.instance_id
        {
            return Err(ServiceProblem::Changed.into());
        }
        self.remember(&mut endpoint)?;
        Ok(endpoint)
    }

    fn launching(&self) -> String {
        format!("launching-{}", self.key())
    }

    /// Note which run this app started, and tell the endpoint.
    fn remember(&self, endpoint: &mut Endpoint) -> Result<(), Failure> {
        let known = self.registration()?;
        if known
            .as_ref()
            .is_some_and(|known| known.device_id != endpoint.device_id)
        {
            return Err(ServiceProblem::Changed.into());
        }
        let launched = self.secrets.load(&self.launching())?.is_some();
        let before = known.as_ref().and_then(|k| k.launched_instance.as_ref());
        let noted = before == Some(&endpoint.instance_id);
        endpoint.ours |= launched || noted;
        if known.is_some() && (noted || !endpoint.ours) {
            return self.launched(launched);
        }
        let record = Registration {
            device_id: endpoint.device_id.clone(),
            launched_instance: endpoint.ours.then(|| endpoint.instance_id.clone()),
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| ServiceProblem::Credentials)?;
        self.secrets
            .save(&format!("device-{}", self.key()), &bytes)?;
        self.launched(launched)
    }

    /// The run that was starting is known now.
    fn launched(&self, was: bool) -> Result<(), Failure> {
        if was {
            self.secrets.delete(&self.launching())?;
        }
        Ok(())
    }

    /// Stop only the exact idle instance this app started.
    pub async fn stop(&self, endpoint: &Endpoint) -> Result<(), Failure> {
        let owned = self
            .registration()?
            .and_then(|known| known.launched_instance);
        if owned.as_deref() != Some(&endpoint.instance_id) {
            return Err(ServiceProblem::Denied.into());
        }
        let args = [
            "stop",
            "--profile",
            self.arg()?,
            "--instance",
            &endpoint.instance_id,
        ];
        let output = self.helper.invoke(&args, &self.control_line()?).await?;
        if Report::read(&output)?.state != "stopped" {
            return Err(Failure::Unconfirmed);
        }
        Ok(())
    }

    pub(crate) async fn call(
        &self,
        endpoint: &Endpoint,
        method: &str,
        body: &str,
    ) -> Result<serde_json::Value, Failure> {
        // Sized up front, because growing would leave a copy of the key behind.
        let control = self.control_line()?;
        let mut input = Zeroizing::new(Vec::with_capacity(control.len() + body.len()));
        input.extend_from_slice(&control);
        input.extend_from_slice(body.as_bytes());
        let args = [
            "api",
            "--profile",
            self.arg()?,
            "--instance",
            &endpoint.instance_id,
            "call",
            method,
            "-",
        ];
        let output = self.helper.invoke(&args, &input).await?;
        serde_json::from_slice(&output).map_err(|_| Failure::Unreadable)
    }
}

fn secret() -> Result<Zeroizing<String>, Failure> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    let mut source =
        std::fs::File::open("/dev/urandom").map_err(|_| ServiceProblem::Credentials)?;
    std::io::Read::read_exact(&mut source, bytes.as_mut())
        .map_err(|_| ServiceProblem::Credentials)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_ref())))
}

fn line(value: &impl Serialize) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(1024));
    serde_json::to_writer(&mut *bytes, value).map_err(|_| ServiceProblem::Credentials)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Connect to this app's own profile, starting its server if needed.
pub async fn connect_managed(
    profile: Profile,
    launch: Launch,
    data: &Path,
    generation: u32,
) -> Result<Arc<Api>, Failure> {
    let endpoint = profile.ensure(&launch).await?;
    let scope = format!("{}/owner", endpoint.device_id);
    let outbox = Outbox::open(data, &scope)?;
    let host = Host::Managed {
        profile,
        endpoint: endpoint.clone(),
        generation,
    };
    Api::connect(host, &endpoint.url, Some(&endpoint.device_id), outbox).await
}

/// Connect to a server someone else runs, with the token they supplied.
/// The actual grant decides what's enabled, never what was asked for.
pub async fn connect_direct(
    url: &str,
    token: Zeroizing<String>,
    device_id: Option<&str>,
    data: Option<&Path>,
) -> Result<Arc<Api>, Failure> {
    let client = Arc::new(Client::new(url, token.to_string())?);
    let hello = client.discover().await?;
    let identity = hello
        .grant
        .as_ref()
        .map_or("unknown", |grant| grant.client_id.as_str());
    let outbox = match data {
        Some(data) => Outbox::open(data, &format!("{}/{identity}", hello.hello.device_id))?,
        None => Outbox::memory(),
    };
    Api::connect(Host::Direct(client), url, device_id, outbox).await
}

/// Whether the server says that this token isn't valid. `false` when it can't
/// be asked.
pub async fn refuses(url: &str, token: &str) -> bool {
    let Ok(client) = Client::new(url, token.to_owned()) else {
        return false;
    };
    let answer = client.request(CLIENT_CURRENT, &Empty {}).await;
    answer.is_err_and(|error| Failure::from(error).revoked())
}

/// `client.issue` input for a deterministic grant, so an uncertain issue
/// recovers the same token after a relaunch.
pub(crate) fn grant_request(
    device: &str,
    issue: &str,
    project: Option<&str>,
    scopes: &[&str],
) -> serde_json::Value {
    let scopes: std::collections::BTreeSet<_> = scopes.iter().copied().collect();
    let mut body = json!({
        "scopes": scopes, "projectId": project, "accountId": null,
        "allowHostShell": scopes.contains("terminal"),
    });
    body["requestId"] = json!(format!(
        "rune-grant-v1-{}",
        hex(&format!("{device}/{issue}/{body}"))
    ));
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_errors_keep_only_the_declared_envelope() {
        assert_eq!(
            rejection("Error: HTTP 409 stale_turn — Another turn started\n\nCaused by: secret"),
            Failure::Rejected {
                status: 409,
                code: "stale_turn".into(),
                message: "Another turn started".into()
            }
        );
        assert_eq!(
            rejection("Error: something with a token"),
            Failure::Unconfirmed
        );
        assert_eq!(
            rejection("Error: Service busy. Let active work finish"),
            ServiceProblem::Busy.into()
        );
    }

    #[test]
    fn a_grant_request_is_stable_until_renewed() {
        let id = |issue, project| {
            grant_request("d", issue, project, &["read", "git"])["requestId"].clone()
        };
        assert_eq!(id("0", Some("p")), id("0", Some("p")));
        assert_ne!(id("0", Some("p")), id("1", Some("p")));
        assert_ne!(id("0", Some("p")), id("0", None));
    }
}
