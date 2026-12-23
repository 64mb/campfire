use std::{io, path::Path, sync::Arc, time::Duration};

use reqwest::{
    StatusCode, Url,
    blocking::{Client, RequestBuilder, Response, multipart},
    redirect::Policy,
};
use serde::Deserialize;
use serde_json::json;

pub type Result<T> = std::result::Result<T, String>;
pub const UNAUTHORIZED: &str = "Sign-in required. Check your credentials or sign in again.";

#[derive(Clone, Debug, Deserialize)]
pub struct Room {
    pub id: u64,
    pub name: String,
    pub kind: String,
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

#[derive(Clone, Debug, Deserialize)]
pub struct Creator {
    pub name: String,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Session {
    user: Creator,
}

#[derive(Debug, Deserialize)]
struct RoomInfo {
    room: Members,
}

#[derive(Debug, Deserialize)]
struct Members {
    members: Vec<Creator>,
}

#[derive(Debug, Deserialize)]
pub struct Body {
    pub plain_text: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub url: String,
    #[serde(default)]
    pub content_type: String,
}

impl Attachment {
    pub fn has_image_preview(&self) -> bool {
        matches!(self.content_type.as_str(), "image/png" | "image/jpeg" | "image/webp")
    }
}

#[derive(Debug, Deserialize)]
pub struct Messages {
    pub messages: Vec<Message>,
    pub before: Option<u64>,
}

#[derive(Clone)]
pub struct Api {
    client: Client,
    jar: Arc<reqwest::cookie::Jar>,
    origin: Arc<str>,
}

#[derive(Deserialize)]
pub struct IceServer {
    pub urls: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub credential: String,
}

#[derive(Deserialize)]
pub struct VoiceStatus {
    #[serde(default)]
    pub ice_servers: Vec<IceServer>,
    pub available: bool,
    pub enabled: bool,
    #[cfg(test)]
    pub participants: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
pub struct VoicePeer {
    pub id: String,
    pub sdp: String,
    pub slot: usize,
}

impl Api {
    pub fn new(server: &str) -> Result<Self> {
        let origin = server_origin(server)?;
        Self::at(&origin, true)
    }

    #[cfg(test)]
    pub fn loopback(origin: &str) -> Result<Self> {
        let url = Url::parse(origin).map_err(|_| "Invalid fixture URL")?;
        if url.scheme() != "http" || url.host_str() != Some("127.0.0.1") || url.origin().ascii_serialization() != origin {
            return Err("The voice fixture must use a loopback HTTP origin".into());
        }
        Self::at(origin, false)
    }

    fn at(origin: &str, https_only: bool) -> Result<Self> {
        let jar = Arc::new(reqwest::cookie::Jar::default());
        Client::builder()
            .cookie_provider(jar.clone())
            .https_only(https_only)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("CampfireDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map(|client| Self { client, jar, origin: origin.into() })
            .map_err(|_| "Could not initialize the HTTPS client".into())
    }

    pub fn session_cookie(&self) -> Option<reqwest::header::HeaderValue> {
        use reqwest::cookie::CookieStore;
        self.jar.cookies(&Url::parse(&format!("{}/cable", self.origin)).ok()?)
    }

    pub fn session_token(&self) -> Option<String> {
        let cookies = self.session_cookie()?;
        let token = cookies.to_str().ok()?.split(';').find_map(|cookie| cookie.trim().strip_prefix("session_token="))?;
        valid_session_token(token).then(|| token.to_owned())
    }

    pub fn restore_session(&self, token: &str) -> Result<Creator> {
        if !valid_session_token(token) {
            return Err("The remembered session token is invalid".into());
        }
        let origin = Url::parse(&self.origin).map_err(|_| "Invalid Campfire origin")?;
        let secure = if origin.scheme() == "https" { "; Secure" } else { "" };
        self.jar.add_cookie_str(&format!("session_token={token}; Path=/; HttpOnly{secure}"), &origin);
        decode::<Session>(self.request(reqwest::Method::GET, "/api/v1/me")).map(|session| session.user)
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    fn request(&self, method: reqwest::Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.origin))
            .header("Origin", &*self.origin)
            .header("Sec-Fetch-Site", "same-origin")
    }

    pub fn sign_in(&self, email: &str, password: &str) -> Result<Creator> {
        decode::<Session>(
            self.request(reqwest::Method::POST, "/api/v1/session").json(&json!({"email_address": email, "password": password})),
        )
        .map(|session| session.user)
    }

    pub fn sign_out(&self) -> Result<()> {
        checked(self.request(reqwest::Method::DELETE, "/api/v1/session")).map(|_| ())
    }

    pub fn rooms(&self) -> Result<Rooms> {
        decode(self.request(reqwest::Method::GET, "/api/v1/rooms"))
    }

    pub fn members(&self, room: u64) -> Result<Vec<Creator>> {
        decode::<RoomInfo>(
            self.request(reqwest::Method::GET, &format!("/api/v1/rooms/{room}?background=1")).timeout(Duration::from_secs(8)),
        )
        .map(|result| result.room.members)
    }

    pub fn image(&self, value: &str, preview: bool) -> Result<cpui::Bitmap> {
        use std::io::{Cursor, Read};
        let mut url = safe_url(value, &self.origin)?;
        let (byte_limit, dimension, thumbnail, alloc) =
            if preview { (8 * 1024 * 1024, 4096, 480, 72 * 1024 * 1024) } else { (2 * 1024 * 1024, 512, 72, 8 * 1024 * 1024) };
        for _ in 0..=4 {
            let response = send(self.client.get(url.clone()).timeout(Duration::from_secs(7)))?;
            if response.status().is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or("Invalid image redirect")?;
                let next = url.join(location).map_err(|_| "Invalid image redirect")?;
                url = safe_url(next.as_str(), &self.origin)?;
                continue;
            }
            check_status(response.status())?;
            let mut bytes = Vec::new();
            response.take(byte_limit + 1).read_to_end(&mut bytes).map_err(|_| "Could not read the image")?;
            if bytes.len() as u64 > byte_limit {
                return Err("Image preview is too large".into());
            }
            let mut decoder = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| "Invalid image")?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(dimension);
            limits.max_image_height = Some(dimension);
            limits.max_alloc = Some(alloc);
            decoder.limits(limits);
            let decoded = decoder.decode().map_err(|_| "Unsupported image")?.thumbnail(thumbnail, thumbnail).into_rgba8();
            return cpui::Bitmap::from_rgba(decoded.width(), decoded.height(), decoded.into_raw())
                .ok_or_else(|| "Invalid image pixels".into());
        }
        Err("Too many image redirects".into())
    }

    pub fn messages(&self, room: u64, before: Option<u64>) -> Result<Messages> {
        let mut req = self.request(reqwest::Method::GET, &format!("/api/v1/rooms/{room}/messages"));
        if let Some(before) = before {
            req = req.query(&[("before", before)]);
        }
        decode(req)
    }

    pub fn send(&self, room: u64, id: &str, body: &str, file: Option<&Path>) -> Result<Message> {
        let req = self.request(reqwest::Method::POST, &format!("/api/v1/rooms/{room}/messages"));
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

    pub fn voice_status(&self, room: u64) -> Result<VoiceStatus> {
        decode(self.request(reqwest::Method::GET, &format!("/rooms/{room}/voice")).timeout(Duration::from_secs(5)))
    }

    pub fn join_voice(&self, room: u64, sdp: String) -> Result<VoicePeer> {
        decode(
            self.request(reqwest::Method::POST, &format!("/rooms/{room}/voice/join"))
                .timeout(Duration::from_secs(8))
                .json(&json!({"sdp":sdp})),
        )
    }

    pub fn leave_voice(&self, room: u64, peer: &str) -> Result<()> {
        let peer = uuid::Uuid::parse_str(peer).map_err(|_| "Campfire returned an invalid voice peer ID")?;
        checked(self.request(reqwest::Method::DELETE, &format!("/rooms/{room}/voice/peers/{peer}")).timeout(Duration::from_secs(5)))
            .map(|_| ())
    }

    pub fn download(&self, attachment: &Attachment, target: &Path) -> Result<()> {
        let mut url = safe_url(&attachment.url, &self.origin)?;
        for _ in 0..=5 {
            let mut response = send(self.client.get(url.clone()))?;
            if response.status().is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or("Invalid attachment redirect")?;
                let next = url.join(location).map_err(|_| "Invalid attachment redirect")?;
                url = safe_url(next.as_str(), &self.origin)?;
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

fn valid_session_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 2048
        && token.bytes().all(|byte| matches!(byte, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e))
}

pub fn server_origin(value: &str) -> Result<String> {
    let url = Url::parse(value.trim()).map_err(|_| "Enter an HTTPS server URL, such as https://chat.example.com")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Enter an HTTPS server origin without a path, query, or credentials".into());
    }
    Ok(url.origin().ascii_serialization())
}

fn safe_url(value: &str, origin: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| "Invalid attachment URL")?;
    if url.origin().ascii_serialization() != origin || !url.username().is_empty() || url.password().is_some() {
        return Err("Campfire refused to download a file from another origin".into());
    }
    Ok(url)
}

fn send(request: RequestBuilder) -> Result<Response> {
    request.send().map_err(|_| "Could not reach the Campfire server".into())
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
        StatusCode::UNAUTHORIZED => Err(UNAUTHORIZED.into()),
        StatusCode::TOO_MANY_REQUESTS => Err("Too many attempts. Try again later.".into()),
        status => Err(format!("Campfire returned HTTP {}", status.as_u16())),
    }
}

#[cfg(test)]
pub fn fixture() -> (u64, [Api; 2]) {
    let read = |key| std::env::var(key).unwrap_or_else(|_| panic!("missing {key}"));
    let origin = read("CAMPFIRE_FIXTURE_ORIGIN");
    let room = read("CAMPFIRE_FIXTURE_ROOM").parse().unwrap();
    let password = read("CAMPFIRE_FIXTURE_PASSWORD");
    let apis = ["CAMPFIRE_FIXTURE_FIRST_EMAIL", "CAMPFIRE_FIXTURE_SECOND_EMAIL"].map(|key| {
        let api = Api::loopback(&origin).unwrap();
        api.sign_in(&read(key), &password).unwrap();
        api
    });
    (room, apis)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "https://campfire.64mb.ru";

    #[test]
    fn server_must_be_an_https_origin() {
        assert_eq!(server_origin(" https://CHAT.example.test:8443/ ").unwrap(), "https://chat.example.test:8443");
        for url in [
            "chat.example.test",
            "http://chat.example.test",
            "https://a@chat.example.test",
            "https://chat.example.test/room",
            "https://chat.example.test/?a",
            "https://chat.example.test/#a",
        ] {
            assert!(server_origin(url).is_err(), "accepted {url}");
        }
    }

    #[test]
    #[ignore = "requires a loopback Campfire backend with test users"]
    fn saved_cookie_restores_a_new_client_and_signout_revokes_it() {
        let (_, [client, _]) = fixture();
        let token = client.session_token().unwrap();
        let restarted = Api::loopback(client.origin()).unwrap();
        assert_eq!(restarted.restore_session(&token).unwrap().name, "administrator");
        restarted.sign_out().unwrap();
        let expired = Api::loopback(client.origin()).unwrap();
        assert_eq!(expired.restore_session(&token).unwrap_err(), UNAUTHORIZED);
    }

    #[test]
    fn session_cookie_rejects_header_delimiters() {
        assert!(valid_session_token("signed%2Fvalue--0123"));
        for invalid in ["", "cookie; Path=/", "cookie\r\nAuthorization: value", "cookie,other", "cookie\"quoted"] {
            assert!(!valid_session_token(invalid));
        }
    }

    #[test]
    fn attachments_must_use_the_server_origin() {
        assert!(safe_url("https://campfire.64mb.ru/rails/file", ORIGIN).is_ok());
        for url in [
            "https://campfire.64mb.ru.example.com/file",
            "http://campfire.64mb.ru/file",
            "https://user@campfire.64mb.ru/file",
            "file:///tmp/file",
        ] {
            assert!(safe_url(url, ORIGIN).is_err(), "accepted {url}");
        }
    }
}
