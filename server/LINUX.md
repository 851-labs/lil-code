# Lil Code as a Linux user service

The service runs under one ordinary Linux account and starts with its systemd user manager. It binds the authenticated HTTP API to loopback. Direct device sync uses the existing profile's address, or loopback for a new profile. A cloud service, root installation and provider login are unnecessary.

## Install

Use Linux with a working systemd user session, systemd 256 or later and user credential encryption. Keep the default user unit directory under `~/.config`. The installer expects a private runtime directory, a home owned by you and installation directories that other users cannot write to. Build with the [server prerequisites](README.md#run-locally) or use a verified local binary.

```sh
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
lil-code service install --profile "$HOME/.local/share/lil-code/profile"
lil-code service status
lil-code service api call server.hello
lil-code service api list
```

Enter a strong passphrase at the hidden prompt. Keep a separate recovery copy. For an existing profile, stop its foreground server first and enter the same passphrase. Automation can supply one line from a private pipe with `--passphrase-stdin`. The installer passes the secret directly to [systemd-creds --user](https://manpages.debian.org/trixie/systemd/systemd-creds.1.en.html). On each start, the [service](linux/lil-code.service) sends the encrypted credential through a private pipe to `systemd-creds --user decrypt` and reads the result into memory. This works on Debian 13 where the user manager may lack permission to decrypt the host key directly. The passphrase stays out of arguments, environment variables, files and logs. Failure to encrypt or decrypt stops setup. The encrypted credential is specific to this machine and user. Protect the account and host accordingly. Processes with the same user privileges and host administrators are inside this trust boundary.

The installer creates a private binary, encrypted credential and configuration under `~/.local/lib/lil-code/` and the unit `~/.config/systemd/user/lil-code.service`. It enables the service for this user. On a headless host the manager may stop at logout unless the administrator has [enabled lingering](https://manpages.debian.org/trixie/systemd/loginctl.1.en.html). Lil Code leaves that policy unchanged.

Provider paths are optional. Pass trusted absolute paths with `--codex` or `--opencode`. The optional `--gh` path enables GitHub operations when provider networking is allowed. Grant provider networking explicitly with `--provider-network`. Linux workers require Bubblewrap and unprivileged user namespaces. To accept direct device connections on a private interface, supply `--peer-bind PRIVATE_IPV4:PORT` at initial installation. Paired profiles keep the same peer address across restarts. Treat `service pair invite` output as a secret. Every full member receives all supported accounts.

## Operate

```sh
lil-code service status
lil-code service logs --lines 50
lil-code service restart
lil-code service stop
lil-code service start
lil-code service uninstall
```

Status reports the user manager state and checks the authenticated API. Logs show only known lifecycle messages. The manager waits for a successful API check on every startup. The service writes its ephemeral local address and owner token to `$XDG_RUNTIME_DIR/lil-code/ready.json` with mode 0600 under a mode 0700 directory. Keep this file private. The scoped `service api` and `service pair` commands read it directly. Each restart rotates the owner token. For other apps, issue limited client grants using the [public API](PROTOCOL.md).

Stop, restart and uninstall refuse while a local turn, approval, terminal, pairing operation or other request is active. Wait for completion or explicitly cancel the turn. A direct systemd stop, machine shutdown or termination signal can still interrupt work. Uninstall removes the installed executable, unit, configuration and encrypted startup credential. It leaves the profile and its contents intact.

If startup fails, check the Linux login session, permissions, profile passphrase, existing profile lock and peer port. Use `systemctl --user status lil-code.service` privately for systemd errors. Avoid sharing raw journal output.

## Verify on a disposable system

With an ordinary, fresh test account in a disposable Linux VM, run `python3 -I -B linux/verify.py --disposable-vm target/release/lil-code` from this directory. This installs a real user unit, opens a local shell, starts a fake turn, tests busy-state refusal and restart, and uninstalls the unit. Use Python 3.11 or later. The check refuses an existing installation.
