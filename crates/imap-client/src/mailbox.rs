use crate::{Mailbox, Stream, connection::append_quoted, wire::Session};
use imap_proto::{MailboxDatum, Outcome, Response, ResponseCode, Status};
use zixcel_mail_core::{Error, Result};

pub(super) async fn examine(session: &mut Session<Stream>, folder: &str) -> Result<Mailbox> {
    let mut command = String::from("EXAMINE ");
    append_quoted(&mut command, folder);
    let mut messages = 0;
    let mut uid_validity = None;
    let done = session
        .command(&command, |response| {
            match response {
                Response::MailboxData(MailboxDatum::Exists(n)) => messages = n,
                Response::Data {
                    status: Status::Ok,
                    outcome,
                } => mailbox_code(outcome, &mut uid_validity)?,
                _ => {}
            }
            Ok(())
        })
        .await
        .map_err(|_| Error("imap_examine_failed"))?;
    mailbox_code(done, &mut uid_validity)?;
    Ok(Mailbox {
        messages,
        uid_validity: uid_validity.ok_or(Error("uid_validity_missing"))?,
    })
}

pub(super) fn mailbox_code(outcome: Outcome<'_>, validity: &mut Option<u32>) -> Result<()> {
    match outcome.code {
        Some(ResponseCode::UidValidity(value)) => {
            if value == 0 || validity.is_some_and(|old| old != value) {
                return Err(Error("uid_validity_changed"));
            }
            *validity = Some(value);
        }
        Some(ResponseCode::ReadWrite) => return Err(Error("imap_read_only_required")),
        _ => {}
    }
    Ok(())
}
