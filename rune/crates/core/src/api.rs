//! One verified connection. Each call uses exactly one authority, chosen
//! before sending. A rejected scoped call is never retried as the owner.

use crate::{
    Failure, Outbox, Prepared, decode,
    service::{Endpoint, Profile, ServiceState, grant_request},
};
use lil_code_client::{Client, Events};
use lil_code_protocol::{
    Catalog, Empty, Grant, Hello, Issued,
    methods::{
        API_LIST, MCP_CALL, MCP_DISCOVER, Method, PROJECT_BIND, QUEUE_LIST, SERVER_HELLO,
        THREAD_LIST,
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Who this app is to the server.
pub enum Host {
    /// This app's own profile. The controller holds owner authority and
    /// issues narrow tokens for everything else.
    Managed {
        profile: Profile,
        endpoint: Endpoint,
        generation: u32,
    },
    /// A supplied token. It might be the owner's or a narrow grant.
    Direct(Arc<Client>),
}

/// The project whose checkout a call touches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reach(pub Option<String>);

/// Chosen per call, before it's sent.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Authority {
    /// Unfiltered `read` and `organize`.
    Reader,
    /// A token for one trusted project with only the scope the method needs.
    Project(String),
    /// The person using this app, acting as the server's owner.
    Owner,
}

impl Authority {
    /// The narrowest authority for a method. Turns, approvals and admin
    /// commands act as the owner because issued tokens can't spend a
    /// subscription or change a thread's access.
    pub fn of<I, O>(method: Method<I, O>, project: Option<&str>) -> Self {
        // The server asks for more than `read` to show the prompts waiting in
        // a conversation that uses an account.
        if method.name() == QUEUE_LIST.name() {
            return Self::Owner;
        }
        match (method.info().grant.as_str(), project) {
            ("discover" | "read" | "organize", _) => Self::Reader,
            (
                "fileRead" | "fileWrite" | "git" | "mcp" | "extension" | "terminal",
                Some(project),
            ) => Self::Project(project.into()),
            _ => Self::Owner,
        }
    }
}

/// One line of the activity log. Never holds input or output.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub took: Duration,
    /// `None` when it succeeded.
    pub failure: Option<Failure>,
}

const FILE_READ: &[&str] = &["read", "fileRead"];

/// Which project token: the project, its scope and its issue.
type ProjectToken = (String, &'static str, String);

pub struct Api {
    host: Host,
    url: String,
    reader: Arc<Client>,
    projects: tokio::sync::Mutex<HashMap<ProjectToken, Arc<Client>>>,
    /// How often each project's tokens were replaced.
    renewals: Mutex<HashMap<String, u32>>,
    /// The managed server stopped answering. Check that it's still the one
    /// at this address before sending it a token again.
    doubted: AtomicBool,
    pub hello: Hello,
    pub catalog: Catalog,
    /// The reader's actual grant. `None` when the server can't report it.
    pub grant: Option<Grant>,
    pub outbox: Outbox,
    log: Mutex<VecDeque<Call>>,
}

impl Api {
    pub(crate) async fn connect(
        host: Host,
        url: &str,
        expected_device: Option<&str>,
        outbox: Outbox,
    ) -> Result<Arc<Self>, Failure> {
        let reader = match &host {
            Host::Direct(client) => client.clone(),
            Host::Managed {
                profile,
                endpoint,
                generation,
            } => {
                let number = generation.to_string();
                issue(profile, endpoint, &number, None, &["read", "organize"]).await?
            }
        };
        let found = reader.discover().await?;
        if expected_device.is_some_and(|id| id != found.hello.device_id) {
            return Err(crate::failure::ServiceProblem::Changed.into());
        }
        let api = Self {
            host,
            url: url.into(),
            reader,
            projects: Default::default(),
            renewals: Mutex::new(outbox.renewals()),
            doubted: AtomicBool::new(false),
            hello: found.hello,
            catalog: found.catalog,
            grant: found.grant,
            outbox,
            log: Default::default(),
        };
        // The connection itself uses these three.
        for name in ["server.hello", "api.list", "client.current"] {
            api.record(name, Instant::now(), None);
        }
        Ok(Arc::new(api))
    }

    pub fn device_id(&self) -> &str {
        &self.hello.device_id
    }

    pub fn endpoint(&self) -> Option<&Endpoint> {
        match &self.host {
            Host::Managed { endpoint, .. } => Some(endpoint),
            Host::Direct(_) => None,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn profile(&self) -> Option<&Profile> {
        match &self.host {
            Host::Managed { profile, .. } => Some(profile),
            Host::Direct(_) => None,
        }
    }

    pub fn has_capability(&self, name: &str) -> bool {
        self.hello.capabilities.iter().any(|c| c == name)
    }

    /// Whether to enable an action: the running server describes the method
    /// as this build expects, and this connection holds the grant.
    pub fn permits<I, O>(
        &self,
        method: Method<I, O>,
        project: Option<&str>,
    ) -> Result<(), Failure> {
        let expected = method.info();
        let offered = self.catalog.methods.iter().any(|m| {
            m.name == expected.name && m.grant == expected.grant && m.mutation == expected.mutation
        });
        if !offered {
            return Err(Failure::Missing(expected.name));
        }
        if let Host::Direct(_) = self.host {
            // An older server that can't report its grant never implies owner.
            let denied = || Failure::NotPermitted(expected.grant.clone());
            let grant = self.grant.as_ref().ok_or_else(denied)?;
            if !grant.allows(&expected.grant) || project.is_some_and(|p| !grant.permits(p)) {
                return Err(denied());
            }
        }
        Ok(())
    }

    pub fn allows<I, O>(&self, method: Method<I, O>, project: Option<&str>) -> bool {
        self.permits(method, project).is_ok()
    }

    /// Unfiltered readers alone may load shared sidebar and account data.
    pub fn unfiltered(&self) -> bool {
        self.grant.as_ref().is_some_and(Grant::unrestricted)
    }

    /// Whether it can only see and start work in one project.
    pub fn one_project(&self) -> bool {
        let grant = self.grant.as_ref();
        matches!(self.host, Host::Direct(_)) && grant.is_some_and(|g| g.project_id.is_some())
    }

    /// Read with the narrowest authority.
    pub async fn read<I: Serialize, O: DeserializeOwned>(
        &self,
        method: Method<I, O>,
        input: &I,
        project: Option<&str>,
    ) -> Result<O, Failure> {
        let value = self.read_json(method, input, project).await?;
        decode(value.to_string().as_bytes()).map_err(|_| Failure::Unreadable)
    }

    /// Read and keep everything the server sent. See [`crate::model::read`].
    pub async fn read_json<I: Serialize, O>(
        &self,
        method: Method<I, O>,
        input: &I,
        project: Option<&str>,
    ) -> Result<Value, Failure> {
        if method.info().mutation {
            return Err(Failure::Invalid(
                "Prepare a command before sending it.".into(),
            ));
        }
        self.permits(method, project)?;
        let input =
            serde_json::to_value(input).map_err(|_| Failure::Invalid("Unreadable input".into()))?;
        let authority = Authority::of(method, project);
        let grant = &method.info().grant;
        let before = self.issue(&authority);
        let mut result = self
            .attempt(method.name(), input.clone(), &authority, grant)
            .await;
        // The refused read did nothing, so it can run again with new access.
        // A tool may have started before its access ended, so it never does.
        let runs = [MCP_CALL.name(), MCP_DISCOVER.name()].contains(&method.name());
        if !runs && result.as_ref().is_err_and(Failure::revoked) {
            // Unless this app's own change just replaced it, a person decides.
            if self.issue(&authority) != before {
                result = self.attempt(method.name(), input, &authority, grant).await;
            }
        }
        result
            // A read changes nothing, so a lost reply is only a lost connection.
            // The server also calls these two reads, but they run a program.
            .map_err(|failure| match failure {
                Failure::Unconfirmed if !runs => Failure::Offline,
                other => other,
            })
    }

    /// Freeze a command, with the narrowest authority that can run it.
    pub fn prepare<I: Serialize, O>(
        &self,
        method: Method<I, O>,
        input: &I,
        project: Option<&str>,
        label: impl Into<String>,
    ) -> Result<Prepared, Failure> {
        self.permits(method, project)?;
        let mut item = Prepared::new(method, input, Authority::of(method, project), label)?;
        item.issue = self.issue(&item.authority);
        Ok(item)
    }

    /// Whether the server would recognize this as the same request.
    pub fn repeatable(&self, item: &Prepared) -> bool {
        item.issue.is_empty() || item.issue == self.issue(&item.authority)
    }

    /// Which client the server sees behind an authority now.
    fn issue(&self, authority: &Authority) -> String {
        let Host::Managed { generation, .. } = &self.host else {
            let client = self.grant.as_ref().map(|grant| grant.client_id.as_str());
            return format!("direct {}", client.unwrap_or_default());
        };
        match authority {
            Authority::Owner => "owner".into(),
            Authority::Reader => generation.to_string(),
            Authority::Project(project) => {
                let renewals = self.renewals.lock().ok();
                let count = renewals.and_then(|all| all.get(project).copied());
                match count {
                    None | Some(0) => generation.to_string(),
                    Some(count) => format!("{generation}.{count}"),
                }
            }
        }
    }

    /// Ask for new tokens for a project from now on. The server deletes the
    /// old ones when its folder or trust changes. Only a person's press may
    /// lead here.
    pub fn renew_project(&self, project: &str) {
        if let (Host::Managed { .. }, Ok(mut all)) = (&self.host, self.renewals.lock()) {
            *all.entry(project.into()).or_default() += 1;
            self.outbox.save_renewals(&all);
        }
    }

    /// Make exactly one attempt. The outbox keeps the command until its
    /// outcome is known. Calling again with the same value is a true retry.
    pub async fn send(&self, item: &Prepared) -> Result<Value, Failure> {
        let info = self
            .catalog
            .methods
            .iter()
            .find(|m| m.name == item.method && m.mutation);
        let info = info.ok_or_else(|| Failure::Missing(item.method.clone()))?;
        if item.body.len() > self.hello.max_request_bytes {
            return Err(Failure::Invalid(
                "This is larger than the server accepts.".into(),
            ));
        }
        if !self.repeatable(item) {
            return Err(Failure::Superseded);
        }
        let earlier = self.outbox.holds(&item.request_id);
        self.outbox.save(item)?;
        let access = match item.value()?.get("projectId").and_then(Value::as_str) {
            Some(project) if item.method == PROJECT_BIND.name() => {
                self.access_to(project, earlier).await
            }
            _ => None,
        };
        let result = self
            .attempt(&item.method, item.value()?, &item.authority, &info.grant)
            .await;
        // A retry that never reached the command says nothing about the
        // attempt before it. Only a real answer settles that one.
        let open = result
            .as_ref()
            .is_err_and(|f| f.uncertain() || (earlier && !f.answers_command()));
        if !open {
            self.outbox.resolve(&item.request_id);
        }
        if let (Ok(_), Some((project, client))) = (&result, access) {
            self.renew_ended(&project, &client).await;
        }
        result
    }

    /// A project's token from just before this app changes its folder, to see
    /// whether that change ends it. None if someone else ended access already,
    /// which this app's change must not excuse. An earlier attempt at the same
    /// change may have ended it, though.
    async fn access_to(&self, project: &str, earlier: bool) -> Option<(String, Arc<Client>)> {
        let Host::Managed {
            profile, endpoint, ..
        } = &self.host
        else {
            return None;
        };
        let tokens = self.projects.lock().await;
        let held = tokens.iter().find(|((id, ..), _)| id == project);
        let client = match held {
            Some((_, client)) => client.clone(),
            // An earlier run of this app may have used it.
            None => {
                let number = self.issue(&Authority::Project(project.into()));
                issue(profile, endpoint, &number, Some(project), FILE_READ)
                    .await
                    .ok()?
            }
        };
        drop(tokens);
        (earlier || !self.ended(&client).await).then(|| (project.into(), client))
    }

    async fn ended(&self, client: &Client) -> bool {
        let seen = client
            .call(THREAD_LIST.name(), &serde_json::json!({}))
            .await;
        self.watched(seen).is_err_and(|failure| failure.revoked())
    }

    /// Renew a project's access if this app's own change just ended it. The
    /// person already asked for what comes next. The server ends access only
    /// when something really changed, and renewing without that would hide the
    /// project's shells. Looking now means a later end is never excused.
    async fn renew_ended(&self, project: &str, client: &Client) {
        let mut tokens = self.projects.lock().await;
        if self.ended(client).await {
            tokens.retain(|(id, ..), _| id != project);
            self.renew_project(project);
        }
    }

    /// Send and decode. An unreadable success stays in the outbox.
    pub async fn command<O: DeserializeOwned>(&self, item: &Prepared) -> Result<O, Failure> {
        self.answer(item).await.map(|(output, _)| output)
    }

    /// The same, with the answer as it came.
    pub async fn answer<O: DeserializeOwned>(
        &self,
        item: &Prepared,
    ) -> Result<(O, Value), Failure> {
        let value = self.send(item).await?;
        match decode(value.to_string().as_bytes()) {
            Ok(output) => Ok((output, value)),
            Err(_) => {
                self.outbox.save(item).ok();
                Err(Failure::Unreadable)
            }
        }
    }

    async fn attempt(
        &self,
        method: &str,
        input: Value,
        authority: &Authority,
        grant: &str,
    ) -> Result<Value, Failure> {
        let started = Instant::now();
        let result = self.dispatch(method, input, authority, grant).await;
        self.record(method, started, result.as_ref().err().cloned());
        result
    }

    async fn dispatch(
        &self,
        method: &str,
        input: Value,
        authority: &Authority,
        grant: &str,
    ) -> Result<Value, Failure> {
        let (profile, endpoint) = match &self.host {
            Host::Direct(client) => return Ok(client.call(method, &input).await?),
            Host::Managed {
                profile, endpoint, ..
            } => (profile, endpoint),
        };
        match authority {
            Authority::Reader => {
                self.assured().await?;
                self.watched(self.reader.call(method, &input).await)
            }
            Authority::Owner => profile.call(endpoint, method, &input.to_string()).await,
            Authority::Project(project) => {
                let scopes: (&'static str, &[&str]) = match grant {
                    "fileRead" => ("fileRead", FILE_READ),
                    "fileWrite" => ("fileWrite", &["read", "fileRead", "fileWrite"]),
                    "git" => ("git", &["read", "git"]),
                    "mcp" => ("mcp", &["read", "mcp"]),
                    "extension" => ("extension", &["read", "extension"]),
                    "terminal" => ("terminal", &["read", "terminal"]),
                    _ => return Err(Failure::NotPermitted(grant.into())),
                };
                self.assured().await?;
                let number = self.issue(authority);
                let key = (project.clone(), scopes.0, number);
                let client = {
                    let mut tokens = self.projects.lock().await;
                    match tokens.get(&key) {
                        Some(client) => client.clone(),
                        None => {
                            let client =
                                issue(profile, endpoint, &key.2, Some(project), scopes.1).await?;
                            tokens.insert(key.clone(), client.clone());
                            client
                        }
                    }
                };
                let result = self.watched(client.call(method, &input).await);
                if result.as_ref().is_err_and(Failure::revoked) {
                    // It stays revoked until `renew_project`.
                    self.projects.lock().await.remove(&key);
                }
                result
            }
        }
    }

    fn watched<T>(&self, result: Result<T, lil_code_client::Error>) -> Result<T, Failure> {
        let result = result.map_err(Failure::from);
        if matches!(result, Err(Failure::Offline | Failure::Unconfirmed)) {
            self.doubt();
        }
        result
    }

    pub(crate) fn doubt(&self) {
        self.doubted.store(true, Ordering::SeqCst);
    }

    /// Never send this app's tokens to whoever took over a stopped server's
    /// address. A supplied address has no such check.
    async fn assured(&self) -> Result<(), Failure> {
        let Host::Managed {
            profile, endpoint, ..
        } = &self.host
        else {
            return Ok(());
        };
        if self.doubted.load(Ordering::SeqCst) {
            if !profile.running(endpoint).await? {
                return Err(Failure::Offline);
            }
            self.doubted.store(false, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Whether this app's own server is running again at a new address.
    pub(crate) async fn moved(&self) -> bool {
        let Host::Managed {
            profile, endpoint, ..
        } = &self.host
        else {
            return false;
        };
        matches!(profile.discover().await,
            Ok(ServiceState::Ready(now)) if now.instance_id != endpoint.instance_id)
    }

    /// The refresh stream. One per connection.
    pub async fn events(&self) -> Result<Events, Failure> {
        let started = Instant::now();
        self.assured().await?;
        let result = self.watched(self.reader.events().await);
        self.record("events", started, result.as_ref().err().cloned());
        result
    }

    /// Check that the server is still the one this app verified.
    pub async fn verify(&self) -> Result<(), Failure> {
        let hello = self.read(SERVER_HELLO, &Empty {}, None).await?;
        if hello.version != 1 {
            return Err(Failure::Unsupported(hello.version.into()));
        }
        if hello.device_id != self.hello.device_id {
            return Err(crate::failure::ServiceProblem::Changed.into());
        }
        self.read(API_LIST, &Empty {}, None).await.map(drop)
    }

    fn record(&self, method: &str, started: Instant, failure: Option<Failure>) {
        #[cfg(any(test, feature = "testing"))]
        crate::testing::ledger(method, failure.as_ref());
        let Ok(mut log) = self.log.lock() else { return };
        if log.len() == 512 {
            log.pop_front();
        }
        log.push_back(Call {
            method: method.into(),
            took: started.elapsed(),
            failure,
        });
    }

    /// Recent calls, oldest first.
    pub fn log(&self) -> Vec<Call> {
        self.log
            .lock()
            .map(|log| log.iter().cloned().collect())
            .unwrap_or_default()
    }
}

async fn issue(
    profile: &Profile,
    endpoint: &Endpoint,
    number: &str,
    project: Option<&str>,
    scopes: &[&str],
) -> Result<Arc<Client>, Failure> {
    let body = grant_request(&endpoint.device_id, number, project, scopes);
    let reply = profile
        .call(endpoint, "client.issue", &body.to_string())
        .await?;
    let issued: Issued = decode(reply.to_string().as_bytes()).map_err(|_| Failure::Unreadable)?;
    Ok(Arc::new(Client::new(&endpoint.url, issued.token)?))
}
