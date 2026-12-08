use std::{io, path::Path, time::Duration};

use reqwest::{
    StatusCode, Url,
    blocking::{Client, RequestBuilder, Response, multipart},
    redirect::Policy,
};
use serde::Deserialize;
use serde_json::json;

const ORIGIN: &str = "https://campfire.64mb.ru";

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Deserialize)]
pub struct Room {
    pub id: u64,
    pub name: String,
    pub involvement: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Rooms {
    pub rooms: Vec<Room>,
    pub last_room_id: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct Message {
    pub id: u64,
    pub creator: Creator,
    pub body: Body,
    pub edited: bool,
    pub attachment: Option<Attachment>,
}

#[derive(Debug, Deserialize)]
pub struct Creator {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct Body {
    pub plain_text: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub struct Messages {
    pub messages: Vec<Message>,
    pub before: Option<u64>,
}

pub struct Api(Client);

impl Api {
    pub fn new() -> Result<Self> {
        Client::builder()
            .cookie_store(true)
            .https_only(true)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("CampfireDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map(Self)
            .map_err(|_| "Could not initialize the HTTPS client".into())
    }

    pub fn sign_in(&self, email: &str, password: &str) -> Result<()> {
        checked(self.0.post(format!("{ORIGIN}/api/v1/session")).json(&json!({"email_address": email, "password": password}))).map(|_| ())
    }

    pub fn sign_out(&self) -> Result<()> {
        checked(self.0.delete(format!("{ORIGIN}/api/v1/session"))).map(|_| ())
    }

    pub fn rooms(&self) -> Result<Rooms> {
        decode(self.0.get(format!("{ORIGIN}/api/v1/rooms")))
    }

    pub fn messages(&self, room: u64, before: Option<u64>) -> Result<Messages> {
        let mut req = self.0.get(format!("{ORIGIN}/api/v1/rooms/{room}/messages"));
        if let Some(before) = before {
            req = req.query(&[("before", before)]);
        }
        decode(req)
    }

    pub fn send(&self, room: u64, id: &str, body: &str, file: Option<&Path>) -> Result<Message> {
        let req = self.0.post(format!("{ORIGIN}/api/v1/rooms/{room}/messages"));
        let req = if let Some(file) = file {
            let form = multipart::Form::new()
                .text("body", body.to_owned())
                .text("client_message_id", id.to_owned())
                .file("attachment", file)
                .map_err(|_| "Could not read the selected attachment")?;
            req.multipart(form)
        } else {
            req.json(&json!({"body":body,"client_message_id":id}))
        };
        decode(req)
    }

    pub fn download(&self, attachment: &Attachment, target: &Path) -> Result<()> {
        let mut url = safe_url(&attachment.url)?;
        for _ in 0..=5 {
            let mut response = send(self.0.get(url.clone()))?;
            if response.status().is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or("Invalid attachment redirect")?;
                let next = url.join(location).map_err(|_| "Invalid attachment redirect")?;
                url = safe_url(next.as_str())?;
                continue;
            }
            check_status(response.status())?;
            let directory = target.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|_| "Could not create a temporary file")?;
            io::copy(&mut response, &mut file).map_err(|_| "The attachment could not be saved")?;
            file.persist(target).map_err(|_| "Could not move the attachment into place")?;
            return Ok(());
        }
        Err("Too many attachment redirects".into())
    }
}

fn safe_url(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| "Invalid attachment URL")?;
    if url.origin().ascii_serialization() != ORIGIN || !url.username().is_empty() || url.password().is_some() {
        return Err("Campfire refused to download a file from another origin".into());
    }
    Ok(url)
}

fn send(request: RequestBuilder) -> Result<Response> {
    request
        .header("Origin", ORIGIN)
        .header("Sec-Fetch-Site", "same-origin")
        .send()
        .map_err(|_| "Could not reach the Campfire server".into())
}

fn checked(request: RequestBuilder) -> Result<Response> {
    let response = send(request)?;
    check_status(response.status())?;
    Ok(response)
}

fn decode<T: serde::de::DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    checked(request)?.json().map_err(|_| "Campfire returned an unexpected response".into())
}

fn check_status(status: StatusCode) -> Result<()> {
    match status {
        status if status.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err("Sign-in required. Check your credentials or sign in again.".into()),
        StatusCode::TOO_MANY_REQUESTS => Err("Too many attempts. Try again later.".into()),
        status => Err(format!("Campfire returned HTTP {}", status.as_u16())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_must_use_the_server_origin() {
        assert!(safe_url("https://campfire.64mb.ru/rails/file").is_ok());
        for url in [
            "https://campfire.64mb.ru.example.com/file",
            "http://campfire.64mb.ru/file",
            "https://user@campfire.64mb.ru/file",
            "file:///tmp/file",
        ] {
            assert!(safe_url(url).is_err(), "accepted {url}");
        }
    }
}
