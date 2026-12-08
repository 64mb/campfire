use std::{
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tungstenite::{Error, Message, client::IntoClientRequest, client_tls_with_config, http::HeaderValue, protocol::WebSocketConfig};

#[derive(Default)]
pub struct Notifications {
    pub waker: OnceLock<cpui::Waker>,
    invalidated: AtomicBool,
    #[cfg(test)]
    confirmed_room: AtomicU64,
}

impl Notifications {
    fn invalidate(&self) {
        if !self.invalidated.swap(true, Ordering::AcqRel) {
            self.wake();
        }
    }

    pub fn take_invalidation(&self) -> bool {
        self.invalidated.swap(false, Ordering::AcqRel)
    }

    pub fn wake(&self) {
        if let Some(waker) = self.waker.get() {
            waker.wake();
        }
    }
}

pub struct Cable {
    room: Arc<AtomicU64>,
    stopped: Arc<AtomicBool>,
    thread: thread::Thread,
}

impl Cable {
    pub fn start(origin: &str, cookie: HeaderValue, notifications: Arc<Notifications>) -> Self {
        let origin = origin.to_owned();
        let room = Arc::new(AtomicU64::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_room = room.clone();
        let worker_stopped = stopped.clone();
        let handle = thread::spawn(move || {
            let mut delay = Duration::from_secs(1);
            while !worker_stopped.load(Ordering::Acquire) {
                let start = Instant::now();
                let result = listen(&origin, &cookie, &worker_room, &worker_stopped, &notifications);
                if matches!(result, Ok(false)) || worker_stopped.load(Ordering::Acquire) {
                    break;
                }
                if start.elapsed() >= Duration::from_secs(20) {
                    delay = Duration::from_secs(1);
                }
                thread::park_timeout(delay);
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        });
        Self { room, stopped, thread: handle.thread().clone() }
    }

    pub fn select_room(&self, room: u64) {
        self.room.store(room, Ordering::Release);
    }
}

impl Drop for Cable {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

fn listen(
    origin: &str,
    cookie: &HeaderValue,
    room: &AtomicU64,
    stopped: &AtomicBool,
    notifications: &Notifications,
) -> Result<bool, Error> {
    let origin_header = HeaderValue::from_str(origin).map_err(std::io::Error::other)?;
    let url = reqwest::Url::parse(origin).map_err(std::io::Error::other)?;
    let host = url.host_str().ok_or_else(|| std::io::Error::other("Missing Campfire WebSocket host"))?;
    let port = url.port_or_known_default().ok_or_else(|| std::io::Error::other("Missing Campfire WebSocket port"))?;
    let mut request = websocket_url(origin).into_client_request()?;
    request.headers_mut().insert("Origin", origin_header);
    request.headers_mut().insert("Sec-WebSocket-Protocol", HeaderValue::from_static("actioncable-v1-json"));
    request.headers_mut().insert("Cookie", cookie.clone());

    let stream = (host, port)
        .to_socket_addrs()?
        .find_map(|address| TcpStream::connect_timeout(&address, Duration::from_secs(3)).ok())
        .ok_or_else(|| std::io::Error::new(ErrorKind::NotConnected, "Campfire WebSocket is unreachable"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let stream_control = stream.try_clone()?;
    let config = WebSocketConfig::default().max_message_size(Some(256 * 1024)).max_frame_size(Some(256 * 1024));
    let (mut socket, _) = client_tls_with_config(request, stream, Some(config), None).map_err(|error| match error {
        tungstenite::HandshakeError::Failure(error) => error,
        tungstenite::HandshakeError::Interrupted(_) => {
            std::io::Error::new(ErrorKind::TimedOut, "Campfire WebSocket handshake timed out").into()
        }
    })?;
    stream_control.set_read_timeout(Some(Duration::from_millis(500)))?;

    let mut welcomed = false;
    let mut subscribed_room = 0;
    let mut room_channel = None;
    let room_list = json!({"channel":"RoomsListChannel"}).to_string();
    let mut last_frame = Instant::now();
    while !stopped.load(Ordering::Acquire) {
        let desired = room.load(Ordering::Acquire);
        if welcomed && desired != subscribed_room {
            if let Some(previous) = room_channel.take() {
                socket.send(command("unsubscribe", previous))?;
            }
            subscribed_room = desired;
            if desired != 0 {
                let identifier = json!({"channel":"MobileRoomChannel", "room_id":desired}).to_string();
                socket.send(command("subscribe", identifier.clone()))?;
                room_channel = Some(identifier);
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                last_frame = Instant::now();
                let Ok(data) = serde_json::from_str::<Value>(&text) else { continue };
                match data["type"].as_str() {
                    Some("welcome") if !welcomed => {
                        socket.send(command("subscribe", room_list.clone()))?;
                        welcomed = true;
                    }
                    Some("disconnect") => return Ok(data["reconnect"].as_bool().unwrap_or(true)),
                    _ if invalidates(&data, &room_list, room_channel.as_deref()) => {
                        notifications.invalidate();
                        #[cfg(test)]
                        if data["type"] == "confirm_subscription" && data["identifier"].as_str() == room_channel.as_deref() {
                            notifications.confirmed_room.store(subscribed_room, Ordering::Release);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Message::Ping(_)) => {
                last_frame = Instant::now();
                socket.flush()?;
            }
            Ok(Message::Close(_)) => return Ok(true),
            Ok(_) => {}
            Err(Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
                    && last_frame.elapsed() < Duration::from_secs(25) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn websocket_url(origin: &str) -> String {
    format!("{}/cable", origin.replacen("http", "ws", 1))
}

fn command(command: &str, identifier: String) -> Message {
    Message::text(json!({"command":command,"identifier":identifier}).to_string())
}

fn invalidates(data: &Value, room_list: &str, room: Option<&str>) -> bool {
    let Some(identifier) = data["identifier"].as_str() else { return false };
    let event = data["message"]["type"].as_str();
    let confirmed = data["type"].as_str() == Some("confirm_subscription");
    (identifier == room_list && (confirmed || event == Some("rooms_changed")))
        || (room == Some(identifier) && (confirmed || event == Some("messages_changed")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_host_matches_the_original_origin_authority() {
        let request = websocket_url("https://campfire.64mb.ru").into_client_request().unwrap();
        assert_eq!(request.headers()["Host"], "campfire.64mb.ru");
        let request = websocket_url("http://127.0.0.1:3044").into_client_request().unwrap();
        assert_eq!(request.headers()["Host"], "127.0.0.1:3044");
    }

    #[test]
    fn subscriptions_refresh_on_confirmation_and_matching_events_only() {
        assert!(invalidates(&json!({"identifier":"list","type":"confirm_subscription"}), "list", Some("current")));
        assert!(invalidates(&json!({"identifier":"current","message":{"type":"messages_changed"}}), "list", Some("current")));
        assert!(!invalidates(&json!({"identifier":"previous","message":{"type":"messages_changed"}}), "list", Some("current")));
        assert!(!invalidates(&json!({"type":"ping"}), "list", None));
    }

    #[test]
    #[ignore = "requires a loopback Campfire backend with two test users in one room"]
    fn receives_message_invalidation_and_downloads_attachment() {
        let (room, [receiver, sender]) = crate::api::fixture();
        let notifications = Arc::new(Notifications::default());
        let socket = Cable::start(receiver.origin(), receiver.session_cookie().unwrap(), notifications.clone());
        socket.select_room(room);
        let wait_for = |ready: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !ready() {
                assert!(Instant::now() < deadline, "Action Cable did not deliver the expected event");
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for(&|| notifications.confirmed_room.load(Ordering::Acquire) == room);
        notifications.take_invalidation();
        let dir = tempfile::tempdir().unwrap();
        let upload = dir.path().join("campfire-fixture.txt");
        std::fs::write(&upload, "Campfire fixture attachment").unwrap();
        let sent = sender.send(room, &uuid::Uuid::new_v4().to_string(), "Desktop fixture", Some(&upload)).unwrap();
        wait_for(&|| notifications.take_invalidation());
        let received = receiver.messages(room, None).unwrap().messages.into_iter().find(|message| message.id == sent.id).unwrap();
        assert_eq!(received.body.plain_text, "Desktop fixture");
        assert!(!received.edited);
        let path = dir.path().join("download.txt");
        std::fs::write(&path, "old file").unwrap();
        receiver.download(&received.attachment.unwrap(), &path).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), std::fs::read(upload).unwrap());

        let image = dir.path().join("campfire-fixture.png");
        image::ImageBuffer::from_pixel(600, 300, image::Rgba([1u8, 2, 3, 255])).save(&image).unwrap();
        let photo = sender.send(room, &uuid::Uuid::new_v4().to_string(), "", Some(&image)).unwrap().attachment.unwrap();
        assert!(photo.has_image_preview());
        assert_eq!(receiver.image(&photo.url, true).unwrap().size(), (480, 240));
    }
}
