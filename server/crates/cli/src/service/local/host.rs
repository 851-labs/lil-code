//! Launch a detached copy of this executable. The inherited stdin socket
//! carries credentials once. Stdout carries the locked directory descriptor
//! across exec so another launcher cannot slip in if the first one exits.

use super::{
    CONTROL_LIMIT,
    channel::{self, Action, Bootstrap, Credentials, Greeting, Reply, Request},
    probe,
    profile::{Profile, Socket},
};
use crate::{serve::Launch, service::files::uid};
use anyhow::{Context, Result, ensure};
use lil_code::{Control, Loopback};
use rustix::io::{FdFlags, fcntl_setfd};
use std::{
    env,
    fs::File,
    io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream as Pipe,
    },
    process::{Command, Stdio},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::oneshot,
    time::{sleep, timeout},
};
use uuid::Uuid;
use zeroize::Zeroizing;

fn pipe(stream: Pipe) -> Result<UnixStream> {
    stream.set_nonblocking(true)?;
    Ok(UnixStream::from_std(stream)?)
}

pub(super) async fn launch(
    profile: Profile,
    credentials: Credentials,
    launch: Launch,
) -> Result<Greeting> {
    let (local, child) = Pipe::pair()?;
    let mut bootstrap = pipe(local)?;
    let mut host = Command::new(env::current_exe()?)
        .args(["service", "host"])
        .env_clear()
        .stdin(OwnedFd::from(child))
        .stdout(profile.into_gate())
        .stderr(Stdio::null())
        .spawn()?;
    channel::send(
        &mut bootstrap,
        &Bootstrap {
            credentials,
            launch,
        },
    )
    .await?;
    let ready = Greeting::receive(&mut bootstrap).await;
    if ready.is_err() {
        // Reap an early failure, but never kill or relaunch a slow child.
        let _ = host.try_wait();
    }
    ready.context("No readiness confirmation. Check the profile and discover again")
}

pub(in crate::service) async fn host() -> Result<()> {
    let (input, output) = (io::stdin(), io::stdout());
    let gate = File::from(output.as_fd().try_clone_to_owned()?);
    let _profile = Profile::inherited(gate)?;
    let mut bootstrap = pipe(Pipe::from(input.as_fd().try_clone_to_owned()?))?;
    ensure!(bootstrap.peer_cred()?.uid() == uid(), "Foreign launcher");
    fcntl_setfd(&input, FdFlags::CLOEXEC)?;
    fcntl_setfd(&output, FdFlags::CLOEXEC)?;
    rustix::process::setsid()?;
    let Bootstrap {
        credentials,
        launch,
    } = timeout(CONTROL_LIMIT, channel::receive(&mut bootstrap)).await??;
    credentials.validate()?;
    let password = credentials
        .passphrase
        .context("Missing launch passphrase")?;
    let (router, token, control) = lil_code::open(
        &env::current_dir()?,
        &password,
        launch.providers(),
        launch.peer_bind,
        false,
    )
    .await?;
    drop(password);
    let server = Loopback::bind(router, 0).await?;
    let (listener, socket) = Socket::bind()?;
    let session = Session {
        launch,
        socket: socket.clone(),
        url: format!("http://{}", server.address()),
        instance_id: Uuid::new_v4().to_string(),
        token: Zeroizing::new(token),
        key: credentials.control_key,
    };
    let (done, mut stopped) = oneshot::channel();
    let mut serving = Box::pin(server.serve(async move {
        let stopper = session.run(bootstrap, listener, &control).await;
        control.shutdown().await;
        let _ = done.send(stopper);
    }));
    // Only after the runtime has finished shutting down, bound the wait
    // for HTTP clients that started an upload and never sent the body.
    let confirmation = tokio::select! {
        reply = &mut stopped => {
            if let Ok(result) = timeout(Duration::from_secs(2), serving).await {
                result?;
            }
            reply?
        }
        result = &mut serving => {
            result?;
            stopped.await?
        }
    };
    socket.remove()?;
    if let Some(mut peer) = confirmation? {
        channel::send(&mut peer, &Reply::Stopped).await?;
    }
    Ok(())
}

struct Session {
    launch: Launch,
    socket: Socket,
    url: String,
    instance_id: String,
    token: Zeroizing<String>,
    key: Zeroizing<String>,
}

impl Session {
    async fn greeting(&self) -> Result<Greeting> {
        let hello = probe(&self.url, self.token.to_string()).await?;
        Ok(Greeting {
            url: self.url.clone(),
            instance_id: self.instance_id.clone(),
            version: hello.version,
            device_id: hello.device_id,
        })
    }

    async fn run(
        self,
        mut bootstrap: UnixStream,
        listener: UnixListener,
        control: &Control,
    ) -> Result<Option<UnixStream>> {
        let mut terminate = signal(SignalKind::terminate())?;
        let greeting = self.greeting().await?;
        // Losing the launcher after unlock must not tear down the server.
        let _ = channel::send(&mut bootstrap, &greeting).await;
        drop(bootstrap);
        loop {
            let accepted = tokio::select! {
                _ = terminate.recv() => return Ok(None),
                accepted = listener.accept() => accepted,
            };
            let Ok((mut peer, _)) = accepted else {
                sleep(Duration::from_millis(100)).await;
                continue;
            };
            // Failed health checks, broken pipes and partial frames can never
            // request a shutdown. Only the atomic idle check can do that.
            if let Ok(Ok(true)) = timeout(CONTROL_LIMIT, self.handle(&mut peer, control)).await {
                return Ok(Some(peer));
            }
        }
    }

    async fn handle(&self, peer: &mut UnixStream, control: &Control) -> Result<bool> {
        ensure!(peer.peer_cred()?.uid() == uid(), "Foreign controller");
        self.socket.verify()?;
        channel::send(peer, &self.greeting().await?).await?;
        let request: Request = channel::receive(peer).await?;
        self.socket.verify()?;
        let reply = if request.instance_id != self.instance_id
            || !bool::from(self.key.as_bytes().ct_eq(request.control_key.as_bytes()))
        {
            Reply::Denied
        } else {
            match request.action {
                Action::Attach => Reply::Attached,
                Action::AttachWith(options) if options == self.launch => Reply::Attached,
                Action::AttachWith(_) => Reply::DifferentOptions,
                Action::Api => Reply::Session(self.token.clone()),
                Action::Stop if control.stop_if_idle()? => return Ok(true),
                Action::Stop => Reply::Busy,
            }
        };
        channel::send(peer, &reply).await?;
        Ok(false)
    }
}
