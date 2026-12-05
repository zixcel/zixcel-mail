use imap_proto::{Outcome, Response, Status};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;
use zixcel_mail_core::{Error, Result};

const MAX_RESPONSE: usize = 128 * 1024;

pub(super) struct Session<S> {
    stream: S,
    pending: Vec<u8>,
    next_tag: u32,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Session<S> {
    pub(super) fn new(stream: S) -> Self {
        Self {
            stream,
            pending: Vec::new(),
            next_tag: 0,
        }
    }

    pub(super) async fn response(&mut self) -> Result<Response<'static>> {
        loop {
            match Response::parse(&self.pending) {
                Ok((remaining, response)) => {
                    let consumed = self.pending.len() - remaining.len();
                    if consumed == 0 {
                        return Err(Error("imap_invalid_response"));
                    }
                    let response = response.into_owned();
                    self.pending.drain(..consumed);
                    return Ok(response);
                }
                Err(error) if error.is_incomplete() => {}
                Err(_) => return Err(Error("imap_invalid_response")),
            }
            let mut chunk = [0; 4096];
            let available = chunk.len().min(MAX_RESPONSE - self.pending.len());
            if available == 0 {
                return Err(Error("imap_response_limit"));
            }
            let n = self
                .stream
                .read(&mut chunk[..available])
                .await
                .map_err(|_| Error("imap_transport_read_failed"))?;
            if n == 0 {
                return Err(Error("imap_connection_closed"));
            }
            self.pending.extend_from_slice(&chunk[..n]);
        }
    }

    pub(super) async fn line(&mut self, line: &str) -> Result<()> {
        self.stream
            .write_all(line.as_bytes())
            .await
            .map_err(|_| Error("imap_transport_write_failed"))?;
        self.stream
            .write_all(b"\r\n")
            .await
            .map_err(|_| Error("imap_transport_write_failed"))?;
        self.stream
            .flush()
            .await
            .map_err(|_| Error("imap_transport_write_failed"))
    }

    pub(super) async fn begin(&mut self, command: &str) -> Result<String> {
        self.next_tag = self
            .next_tag
            .checked_add(1)
            .ok_or(Error("imap_tag_limit"))?;
        let tag = format!("Z{:08X}", self.next_tag);
        let line = Zeroizing::new(format!("{tag} {command}"));
        self.line(&line).await?;
        Ok(tag)
    }

    pub(super) async fn finish(
        &mut self,
        expected: &str,
        allow_bye: bool,
        mut handle: impl FnMut(Response<'static>) -> Result<()>,
    ) -> Result<Outcome<'static>> {
        loop {
            match self.response().await? {
                Response::Done {
                    tag,
                    status: Status::Ok,
                    outcome,
                } if tag.0 == expected => {
                    return Ok(outcome);
                }
                Response::Done { .. } | Response::Continue(_) => {
                    return Err(Error("imap_command_failed"));
                }
                Response::Data {
                    status: Status::Bye,
                    ..
                } if !allow_bye => {
                    return Err(Error("imap_connection_closed"));
                }
                response => handle(response)?,
            }
        }
    }

    pub(super) async fn command(
        &mut self,
        command: &str,
        handle: impl FnMut(Response<'static>) -> Result<()>,
    ) -> Result<Outcome<'static>> {
        let tag = self.begin(command).await?;
        self.finish(&tag, command == "LOGOUT", handle).await
    }
}

#[cfg(test)]
mod tests;
