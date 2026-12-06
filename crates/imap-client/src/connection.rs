use crate::{Auth, Credentials, Endpoint, Error, Result, Stream, wire::Session};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use imap_proto::{Response, Status};
use zeroize::Zeroizing;

pub(super) async fn login(
    endpoint: &Endpoint,
    credentials: &Credentials,
    trust: &zixcel_mail_core::TlsTrust,
) -> Result<Session<Stream>> {
    let tcp = zixcel_mail_core::connect(endpoint).await?;
    let tls = zixcel_mail_core::tls_with_trust(tcp, &endpoint.host, trust).await?;
    let mut session = Session::new(tls);
    if !matches!(
        session.response().await,
        Ok(Response::Data {
            status: Status::Ok,
            ..
        })
    ) {
        return Err(Error("imap_greeting_failed"));
    }
    let status = match credentials.auth() {
        Auth::Password => {
            let mut cmd = Zeroizing::new(String::from("LOGIN "));
            append_quoted(&mut cmd, credentials.user());
            cmd.push(' ');
            append_quoted(&mut cmd, credentials.secret());
            session.command(&cmd, |_| Ok(())).await.map(|_| ())
        }
        Auth::Xoauth2 => xoauth2(&mut session, credentials).await,
    };
    status.map_err(|_| Error("imap_authentication_failed"))?;
    Ok(session)
}

async fn xoauth2(session: &mut Session<Stream>, credentials: &Credentials) -> Result<()> {
    let tag = session.begin("AUTHENTICATE XOAUTH2").await?;
    loop {
        match session.response().await? {
            Response::Continue(outcome)
                if outcome.information.as_deref().unwrap_or("").is_empty() =>
            {
                break;
            }
            Response::Capabilities(_)
            | Response::Data {
                status: Status::Ok, ..
            } => {}
            _ => return Err(Error("imap_authentication_failed")),
        }
    }
    {
        let mut payload = Zeroizing::new(String::from("user="));
        payload.push_str(credentials.user());
        payload.push_str("\x01auth=Bearer ");
        payload.push_str(credentials.secret());
        payload.push_str("\x01\x01");
        let encoded = Zeroizing::new(STANDARD.encode(payload.as_bytes()));
        session.line(&encoded).await?;
    }
    loop {
        match session.response().await? {
            Response::Done {
                tag: actual,
                status: Status::Ok,
                ..
            } if actual.0 == tag => return Ok(()),
            Response::Continue(_) => {
                // An OAuth error challenge is answered with an empty response, never with the token again.
                session.line("").await?;
                return Err(Error("imap_authentication_failed"));
            }
            Response::Capabilities(_)
            | Response::Data {
                status: Status::Ok, ..
            } => {}
            _ => return Err(Error("imap_authentication_failed")),
        }
    }
}

pub(super) fn append_quoted(dst: &mut String, value: &str) {
    dst.push('"');
    for ch in value.chars() {
        if matches!(ch, '"' | '\\') {
            dst.push('\\');
        }
        dst.push(ch);
    }
    dst.push('"');
}
