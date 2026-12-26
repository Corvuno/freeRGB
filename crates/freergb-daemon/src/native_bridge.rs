//! User-side Rust transport to the authenticated protected service, through the
//! bundled C# relay (which opens the restricted pipe without generic-write rights).
use crate::native_session::NativeSessionClient;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, BufReader, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

pub struct NativeBridge {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _child: Child,
}
impl AsyncRead for NativeBridge {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.output).poll_read(cx, buffer)
    }
}
impl AsyncWrite for NativeBridge {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.input).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.input).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.input).poll_shutdown(cx)
    }
}

/// `control_id` selects this session's protected authorization, so several
/// channels can be authorized and run at the same time.
pub async fn connect(
    helper: PathBuf,
    control_id: String,
) -> Result<NativeSessionClient<NativeBridge>, String> {
    // Tests run it against a script.
    if !cfg!(any(windows, test)) {
        return Err("Native mainboard bridge is Windows-only".into());
    }
    let helper = helper
        .canonicalize()
        .map_err(|_| "Mainboard helper not found")?;
    let mut command = Command::new(helper);
    if !control_id.is_empty() {
        command.arg("--control-relay").arg(&control_id);
    } else {
        command.arg("--control-relay");
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Native relay startup failed: {error}"))?;
    let input = child.stdin.take().ok_or("Native relay stdin unavailable")?;
    let mut output = BufReader::new(
        child
            .stdout
            .take()
            .ok_or("Native relay stdout unavailable")?,
    );
    let mut ready = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(25),
        (&mut output).take(64).read_until(b'\n', &mut ready),
    )
    .await
    .map_err(|_| "Protected session startup deadline exceeded")?
    .map_err(|_| "Protected session refused or disconnected")?;
    if ready != b"ready\n" && ready != b"ready\r\n" {
        return Err(
            "Protected session not ready; check protected commissioning authorization".into(),
        );
    }
    NativeSessionClient::from_authenticated_transport(NativeBridge {
        input,
        output,
        _child: child,
    })
    .await
}

/// `tiered` is `None` for the legacy verified record; otherwise the support
/// tier and channel role written into the protected authorization (UAC).
pub async fn authorize(
    helper: &std::path::Path,
    control: &str,
    temperature: &str,
    rpm: &str,
    critical: u8,
    minimum: u8,
    tiered: Option<(&str, freergb_control::channels::ChannelRole)>,
) -> Result<(), String> {
    let mut command = Command::new(helper);
    command.args([
        "--request-control-authorization",
        control,
        temperature,
        rpm,
        &critical.to_string(),
        &minimum.to_string(),
    ]);
    if let Some((tier, role)) = tiered {
        command.args([
            tier,
            match role {
                freergb_control::channels::ChannelRole::Fan => "fan",
                freergb_control::channels::ChannelRole::Pump => "pump",
            },
        ]);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let status = tokio::time::timeout(Duration::from_secs(125), command.status())
        .await
        .map_err(|_| "UAC authorization timed out; no control started")?
        .map_err(|error| format!("Control authorization failed: {error}"))?;
    if !status.success() {
        return Err("Mainboard control authorization was refused or cancelled".into());
    }
    Ok(())
}
