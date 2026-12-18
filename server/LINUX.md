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

Status reports the user manager state and checks the authenticated API. Logs show only known lifecycle messages. The manager waits for a successful API check on every startup. The service writes its ephemeral local address and owner token to `$XDG_RUNTIME_DIR/lil-code/ready.json` with mode 0600 under a mode 0700 directory. Keep this file private. The `service api`, `service pair` and `service terminal` commands read it directly. For an interactive shell, run `lil-code service terminal open PROJECT_ID` and use Ctrl-] to detach. Each restart rotates the owner token. For other apps, issue limited client grants using the [public API](PROTOCOL.md).

Stop, restart and uninstall refuse while a local turn, approval, terminal, pairing operation or other request is active. Wait for completion or explicitly cancel the turn. A direct systemd stop, machine shutdown or termination signal can still interrupt work. Uninstall removes the installed executable, unit, configuration and encrypted startup credential. It leaves the profile and its contents intact.

If startup fails, check the Linux login session, permissions, profile passphrase, existing profile lock and peer port. Use `systemctl --user status lil-code.service` privately for systemd errors. Avoid sharing raw journal output.

## Diagnose a host

```sh
lil-code service diagnostics
```

Diagnostics reports CLI and service versions, authenticated API health, whether the unit matches this build, whether a private encrypted credential file exists, and suggested checks. A short Bubblewrap probe runs `/usr/bin/true` in isolated namespaces. It does not launch a provider or verify every provider-specific sandbox requirement. A missing sandbox can leave the API usable while preventing provider execution. The report omits log lines, paths, profile contents, tokens and device IDs.

## Upgrade or roll back

Obtain a local release binary and its SHA-256 digest through an independently trusted source. The digest authorizes running that binary as your user. Computing the expected digest from an untrusted download alone provides no authenticity.

```sh
lil-code service upgrade --artifact "$LOCAL_BINARY" --sha256 "$TRUSTED_SHA256"
lil-code service status
lil-code service rollback
```

Upgrade requires a healthy service. The installer hashes a private copy and checks the binary's service, profile and API compatibility before stopping the old process. Stop refuses while work is active. The installer retains one previous executable and SHA-256 digest, replaces the active executable atomically and checks authenticated startup. If the candidate fails to start, it attempts to restore and start the retained copy, then reports failure even when recovery succeeded. Use `rollback` to switch back explicitly. Retained image integrity depends on the security of the local user account.

The executable changes independently from the profile, unit and encrypted credential. Use compatible releases only. Rollback does not undo database changes. Back up your profile before upgrading. There is no automatic download, background updater or remote update channel.

## Check a disposable Linux VM

The Rust tests use temporary profiles, a real loopback server and simulated service-manager commands. The opt-in smoke test additionally installs a real user unit in a **fresh disposable Linux VM**. Use an ordinary user with systemd 256+, a functioning user manager, Python 3.11+ and no existing Lil Code service or installation files.

```sh
cargo test --locked -j 2 --bin lil-code service::
cargo test --locked -j 2 --lib maintenance::
cargo build --locked -j 2
python3 -I -B linux/verify.py --disposable-vm target/debug/lil-code
```

The smoke test generates a temporary passphrase in memory. It exercises user credentials, startup, authenticated health, token rotation, a verified local update, rollback, rejection of a bad digest and recovery after a failed launch. It uninstalls the test service and verifies that the encrypted profile survives before deleting the temporary test data. No provider or paired host is required.
