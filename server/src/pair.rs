//! Pair a full replica using a short-lived invitation.

use anyhow::{Result, ensure};
use clap::Subcommand;
use lil_code_client::Client;
use lil_code_protocol::{
    Invite, Join,
    methods::{DEVICE_INVITE, DEVICE_JOIN},
};
use qrcode::{QrCode, render::unicode::Dense1x2};
use std::io::{self, IsTerminal, Read};
use zeroize::{Zeroize, Zeroizing};

#[derive(Subcommand)]
pub(crate) enum Pair {
    /// Print a private QR and code. The invitation expires in five minutes.
    Invite {
        /// Write only the secret code to a private pipe
        #[arg(long)]
        code_only: bool,
    },
    /// Trust every member with all supported accounts and shared data
    Join {
        /// Read the private code from a pipe instead of a hidden prompt
        #[arg(long)]
        code_stdin: bool,
    },
}

impl Pair {
    pub(crate) async fn execute(self, client: Client) -> Result<()> {
        let request_id = uuid::Uuid::new_v4().to_string();
        match self {
            Self::Invite { code_only } => {
                ensure!(
                    code_only || io::stdout().is_terminal(),
                    "Use --code-only with a private pipe"
                );
                let mut invite = client
                    .request(DEVICE_INVITE, &Invite { request_id })
                    .await?;
                invite.qr_svg.zeroize();
                let code = Zeroizing::new(invite.code);
                if !code_only {
                    show_qr(&code)?;
                }
                println!("{}", code.as_str());
            }
            Self::Join { code_stdin } => {
                let code = read_code(code_stdin)?;
                let mut input = Join {
                    request_id,
                    code: code.trim().into(),
                };
                let result = client.request(DEVICE_JOIN, &input).await;
                input.code.zeroize();
                println!("{}", serde_json::to_string(&result?)?);
            }
        }
        Ok(())
    }
}

fn show_qr(code: &str) -> Result<()> {
    let qr = QrCode::new(code.as_bytes())?.render::<Dense1x2>().build();
    eprintln!("Keep this private. Pairing shares all accounts with the new device.");
    // Force black on white on both light and dark terminals.
    for line in qr.lines() {
        println!("\x1b[30;107m{line}\x1b[0m");
    }
    eprintln!("Scan or enter the code on the joining device within five minutes.");
    Ok(())
}

fn read_code(from_pipe: bool) -> Result<Zeroizing<String>> {
    if from_pipe {
        ensure!(
            !io::stdin().is_terminal(),
            "Supply a private pipe or omit --code-stdin"
        );
        let mut code = Zeroizing::new(String::new());
        io::stdin().take(258).read_to_string(&mut code)?;
        ensure!(code.len() <= 257, "Invitation is too long");
        Ok(code)
    } else {
        eprintln!("Joining shares all supported accounts and history with the group.");
        Ok(Zeroizing::new(rpassword::prompt_password(
            "Private invitation code: ",
        )?))
    }
}
