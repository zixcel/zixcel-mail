use crate::{
    Headers, Selection, Stream,
    mailbox::{examine, mailbox_code},
    wire::Session,
};
use imap_proto::{AttributeValue, MessageSection, Response, SectionPath, Status};
use std::collections::BTreeSet;
use zixcel_mail_core::{Error, Result};

const MAX_HEADER: usize = 65_536;

pub(super) async fn headers(
    session: &mut Session<Stream>,
    folder: &str,
    selection: &Selection,
) -> Result<Vec<Headers>> {
    let mailbox = examine(session, folder).await?;
    if mailbox.uid_validity != selection.uid_validity {
        return Err(Error("uid_validity_changed"));
    }
    let set = selection
        .uids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    let mut validity = Some(selection.uid_validity);
    let done = session
        .command(
            &format!("UID FETCH {set} (UID BODY.PEEK[HEADER]<0.{MAX_HEADER}>)"),
            |response| {
                match response {
                    Response::Fetch(_, attrs) => {
                        if let Some(item) = read_header(attrs)? {
                            if !selection.uids.contains(&item.uid) || !seen.insert(item.uid) {
                                return Err(Error("unexpected_uid"));
                            }
                            result.push(item);
                        }
                    }
                    Response::Data {
                        status: Status::Ok,
                        outcome,
                    } => mailbox_code(outcome, &mut validity)?,
                    Response::Expunge(_) | Response::Vanished { .. } => {
                        return Err(Error("messages_missing_or_changed"));
                    }
                    _ => {}
                }
                Ok(())
            },
        )
        .await?;
    mailbox_code(done, &mut validity)?;
    if result.len() != selection.uids.len() {
        return Err(Error("messages_missing_or_changed"));
    }
    Ok(result)
}

fn read_header(attrs: Vec<AttributeValue<'static>>) -> Result<Option<Headers>> {
    let mut uid = None;
    let mut header = None;
    for attr in attrs {
        match attr {
            AttributeValue::Uid(n) => {
                if uid.replace(n).is_some() {
                    return Err(Error("unexpected_uid"));
                }
            }
            AttributeValue::BodySection {
                section: Some(SectionPath::Full(MessageSection::Header)),
                index: Some(0),
                data: Some(bytes),
            } => {
                if header.replace(bytes).is_some() {
                    return Err(Error("unexpected_header"));
                }
            }
            AttributeValue::BodySection { .. } | AttributeValue::Rfc822Header(_) => {
                return Err(Error("unexpected_header"));
            }
            _ => {}
        }
    }
    let Some(header) = header else {
        // A flags-only unsolicited FETCH is not a requested header.
        return Ok(None);
    };
    let uid = uid.ok_or(Error("uid_missing"))?;
    if header.len() >= MAX_HEADER || !header.ends_with(b"\r\n\r\n") {
        return Err(Error("header_incomplete_or_large"));
    }
    Ok(Some(Headers {
        uid,
        raw: header.into_owned(),
    }))
}
