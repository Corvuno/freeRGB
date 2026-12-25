//! Raw report transport.

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("device not found or could not be opened: {0}")]
    Open(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("timed out waiting for a response")]
    Timeout,
    #[error("device disconnected")]
    Disconnected,
}

/// One opened HID interface.
///
/// Buffers passed to [`HidTransport::write`] start with the report ID byte
/// (`0x00` for devices without numbered reports), exactly as hidapi expects.
pub trait HidTransport: Send {
    /// Writes one output report. Implementations pad to
    /// [`HidTransport::output_report_len`] with zeros.
    fn write(&mut self, report: &[u8]) -> Result<usize, TransportError>;

    /// Reads one input report into `buf`. Returns `Ok(0)` on timeout.
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, TransportError>;

    /// Output report length including the report ID byte.
    fn output_report_len(&self) -> usize;

    /// Input report length including the report ID byte (if any).
    fn input_report_len(&self) -> usize;

    /// Sends one feature report (first byte is the report ID). Transports
    /// without feature report support refuse.
    fn send_feature(&mut self, _report: &[u8]) -> Result<usize, TransportError> {
        Err(TransportError::Io(
            "feature reports are not supported".into(),
        ))
    }

    /// Reads one feature report; `buf[0]` selects the report ID.
    fn get_feature(&mut self, _buf: &mut [u8]) -> Result<usize, TransportError> {
        Err(TransportError::Io(
            "feature reports are not supported".into(),
        ))
    }

    /// Read-only identity strings. Unsupported transports fail closed.
    fn serial_string(&mut self) -> Result<Option<String>, TransportError> {
        Err(TransportError::Io("serial string is not supported".into()))
    }
    fn product_string(&mut self) -> Result<Option<String>, TransportError> {
        Err(TransportError::Io("product string is not supported".into()))
    }

    /// Discards pending input reports.
    fn drain(&mut self) -> Result<(), TransportError> {
        let mut buf = vec![0u8; self.input_report_len().max(1)];
        while self.read_timeout(&mut buf, 0)? > 0 {}
        Ok(())
    }
}

impl<T: HidTransport + ?Sized> HidTransport for Box<T> {
    fn write(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        (**self).write(report)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, TransportError> {
        (**self).read_timeout(buf, timeout_ms)
    }
    fn output_report_len(&self) -> usize {
        (**self).output_report_len()
    }
    fn input_report_len(&self) -> usize {
        (**self).input_report_len()
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<usize, TransportError> {
        (**self).send_feature(report)
    }
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, TransportError> {
        (**self).get_feature(buf)
    }
    fn serial_string(&mut self) -> Result<Option<String>, TransportError> {
        (**self).serial_string()
    }
    fn product_string(&mut self) -> Result<Option<String>, TransportError> {
        (**self).product_string()
    }
    fn drain(&mut self) -> Result<(), TransportError> {
        (**self).drain()
    }
}
