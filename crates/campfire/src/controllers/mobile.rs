//! versioned JSON interface for native clients, sharing web authentication and room authorization

use campfire_db::{Message, Room};
use campfire_kit::{Ctx, Result, StatusCode, format, halt};
use serde_json::{Value, json};

use super::{messages as web_messages, presenters, sessions};
use crate::app::AppCtx;
use crate::concerns::{self, Before, require_current_user};

fn render(c: &mut Ctx, status: StatusCode, value: Value) -> Result {
    Ok(c.render(status, &format::JSON, value.to_string()))
}

async fn before(c: &mut Ctx) -> Result<()> {
    if !concerns::restore_authentication(c).await? {
        return halt(render(c, StatusCode::UNAUTHORIZED, json!({"error":"unauthorized"}))?);
    }
    concerns::before_actions(c, Before::default()).await
}

pub async fn create_session(c: &mut Ctx) -> Result {
    concerns::before_actions(c, Before::default().allow_unauthenticated_access()).await?;
    let key = format!("rate-limit:sessions:{}", c.request.remote_ip()?);
    if sessions::increment(&key, c.now()) > sessions::RATE_LIMIT_TO {
        return render(c, StatusCode::TOO_MANY_REQUESTS, json!({"error":"unauthorized"}));
    }
    let user = match (c.param_str("email_address"), c.param_str("password")) {
        (Some(email), Some(password)) => concerns::authenticate_by(c, email.to_owned(), password.to_owned()).await?,
        _ => None,
    };
    let Some(user) = user else { return render(c, StatusCode::UNAUTHORIZED, json!({"error":"unauthorized"})) };
    concerns::start_new_session_for(c, user).await?;
    user_response(c)
}

pub async fn destroy_session(c: &mut Ctx) -> Result {
    before(c).await?;
    concerns::terminate_current_session(c).await?;
    Ok(c.head(StatusCode::NO_CONTENT))
}

fn user_response(c: &mut Ctx) -> Result {
    let user = presenters::user_json(&c.app().secrets, &c.url_for(""), require_current_user(c)?);
    render(c, StatusCode::OK, json!({"user":user}))
}

pub async fn me(c: &mut Ctx) -> Result {
    before(c).await?;
    user_response(c)
}

pub async fn rooms(c: &mut Ctx) -> Result {
    before(c).await?;
    let user = require_current_user(c)?.clone();
    let app = c.app().clone();
    let base_url = c.url_for("");
    let rooms = c.app().read(move |conn| {
        let presenter = presenters::Presenter::new(conn, &app, None);
        Room::for_user(conn, user.id)?.iter().map(|room| {
            let avatars = if room.direct() {
                let participants = room.users(conn)?;
                let mut members: Vec<_> = participants.iter().filter(|member| member.id != user.id).collect();
                if members.is_empty() {
                    members.push(&user);
                }
                members.into_iter().take(4).map(|member| {
                    let summary = presenters::user_json(&app.secrets, &base_url, member);
                    json!({"name":summary.name,"avatar_url":summary.avatar_url})
                }).collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            Ok(json!({"id":room.id,"name":presenter.room_display_name(room, Some(&user))?,"kind":if room.direct() {"direct"} else if room.open() {"open"} else {"closed"},"avatars":avatars}))
        }).collect::<campfire_db::Result<Vec<_>>>()
    }).await?;
    render(c, StatusCode::OK, json!({"rooms":rooms}))
}

pub async fn messages(c: &mut Ctx) -> Result {
    before(c).await?;
    let (_, room) = concerns::set_room(c).await?;
    let messages = web_messages::find_paged_messages(c, &room).await?;
    let app = c.app().clone();
    let base_url = c.url_for("");
    let body = c
        .app()
        .read(move |conn| {
            let before = match messages.first() {
                Some(message) if Message::exists_before(conn, room.id, message)? => Some(message.id),
                _ => None,
            };
            let after = match messages.last() {
                Some(message) if Message::exists_after(conn, room.id, message)? => Some(message.id),
                _ => None,
            };
            let messages =
                messages.iter().map(|message| message_json(conn, &app, &base_url, message)).collect::<campfire_db::Result<Vec<_>>>()?;
            Ok(json!({"messages":messages,"before":before,"after":after}))
        })
        .await?;
    render(c, StatusCode::OK, body)
}

pub async fn create_message(c: &mut Ctx) -> Result {
    before(c).await?;
    let (_, room) = concerns::set_room(c).await?;
    let key = c.param_str("client_message_id").filter(|key| !key.is_empty() && key.len() <= 128).map(str::to_owned);
    let Some(key) = key else { return render(c, StatusCode::UNPROCESSABLE_ENTITY, json!({"error":"client_message_id_required"})) };
    let body = c.param_str("body").map(str::to_owned);
    let attachment = match web_messages::attachment_assignment(&c.params)? {
        Some(presenters::attachments::Assignment::Create(upload)) => Some(presenters::attachments::Assignment::Create(upload)),
        Some(presenters::attachments::Assignment::Invalid) => {
            return render(c, StatusCode::UNPROCESSABLE_ENTITY, json!({"error":"invalid_attachment"}));
        }
        _ => None,
    };
    if body.as_ref().is_none_or(|body| body.trim().is_empty()) && attachment.is_none() {
        return render(c, StatusCode::UNPROCESSABLE_ENTITY, json!({"error":"message_required"}));
    }
    let attributes = web_messages::MessageParams { body, attachment, client_message_id: Some(key) };
    let (message, created) = web_messages::create_message_inner(c, &room, attributes, true).await?;
    if created {
        web_messages::broadcast_create(c, &room, &message).await?;
        web_messages::deliver_webhooks_to_bots(c, &room, &message).await?;
    }
    let app = c.app().clone();
    let base_url = c.url_for("");
    let body = c.app().read(move |conn| message_json(conn, &app, &base_url, &message)).await?;
    render(c, if created { StatusCode::CREATED } else { StatusCode::OK }, body)
}

fn message_json(conn: &campfire_db::Connection, app: &crate::app::App, base_url: &str, message: &Message) -> campfire_db::Result<Value> {
    let presenter = presenters::Presenter::new(conn, app, None);
    let mut value = serde_json::to_value(presenter.message_json(message, base_url)?).map_err(campfire_db::Error::other)?;
    value["client_message_id"] = json!(message.client_message_id);
    let blob = campfire_storage::Blob::attached(conn, "Message", message.id, "attachment").map_err(crate::active_storage::storage_error)?;
    value["attachment"] = match blob {
        Some(blob) => {
            json!({"filename":blob.filename.to_string(),"content_type":blob.content_type,"byte_size":blob.byte_size,"url":format!("{}{}", base_url.trim_end_matches('/'), campfire_storage::paths::blob_redirect_path(&app.storage.verifier, &blob, Some("attachment")))})
        }
        None => Value::Null,
    };
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controllers::presenters::test_support::*;
    use axum::http::Method;

    #[tokio::test]
    async fn requires_session_and_preserves_csrf() {
        let app = TestApp::boot_fixtures().await;
        let mut client = app.anonymous();
        assert_eq!(client.get("/api/v1/me").await.status, StatusCode::UNAUTHORIZED);
        let rejected = client
            .send(
                Req::new(Method::POST, "/api/v1/session")
                    .header("sec-fetch-site", "cross-site")
                    .header("origin", "http://evil.test")
                    .form(&[("email_address", "david@37signals.com"), ("password", "secret123456")]),
            )
            .await;
        assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
        let signed_in = client
            .write(
                Req::new(Method::POST, "/api/v1/session")
                    .header("content-type", "application/json")
                    .body(r#"{"email_address":"david@37signals.com","password":"secret123456"}"#),
            )
            .await;
        assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.text());
        assert_eq!(client.get("/api/v1/me").await.json()["user"]["id"], DAVID);
        let signed_out = client.write(Req::new(Method::DELETE, "/api/v1/session")).await;
        assert_eq!(signed_out.status, StatusCode::NO_CONTENT);
        assert_eq!(client.get("/api/v1/me").await.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn room_avatars_include_only_direct_room_participants() {
        let app = TestApp::boot_fixtures().await;
        let mut client = app.david();
        let response = client.get("/api/v1/rooms").await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let body = response.json();
        let rooms = body["rooms"].as_array().unwrap();
        assert!(!rooms.iter().any(|room| room["id"] == DIRECT_KEVIN_BENDER));
        let direct = rooms.iter().find(|room| room["id"] == DIRECT_DAVID_JASON).unwrap();
        let avatars = direct["avatars"].as_array().unwrap();
        assert_eq!(avatars.len(), 1);
        assert_eq!(avatars[0]["name"], "Jason");
        let secrets = app.booted.app.secrets.clone();
        let expected = app
            .db()
            .read(move |conn| {
                let user = campfire_db::User::find(conn, JASON)?;
                Ok(presenters::user_json(&secrets, "http://campfire.test", &user).avatar_url)
            })
            .await
            .unwrap();
        assert_eq!(avatars[0]["avatar_url"], expected);
        assert_eq!(avatars[0].as_object().unwrap().len(), 2);
        assert!(!avatars[0].as_object().unwrap().contains_key("email_address"));
        for room in rooms.iter().filter(|room| room["kind"] != "direct") {
            assert_eq!(room["avatars"], json!([]));
        }
    }

    #[tokio::test]
    async fn rejects_empty_or_malformed_attachments_without_persisting_messages() {
        let app = TestApp::boot_fixtures().await;
        let mut client = app.david();
        let count = app.db().read(|conn| Message::count_in_room(conn, ALL_TALK)).await.unwrap();
        for attachment in [Value::Null, json!(""), json!("invalid"), json!({}), json!(false)] {
            let response = client
                .write(
                    Req::new(Method::POST, &format!("/api/v1/rooms/{ALL_TALK}/messages"))
                        .header("content-type", "application/json")
                        .body(json!({"client_message_id":"invalid-attachment","attachment":attachment}).to_string()),
                )
                .await;
            assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", response.text());
        }
        assert_eq!(app.db().read(|conn| Message::count_in_room(conn, ALL_TALK)).await.unwrap(), count);
    }

    #[tokio::test]
    async fn corrupt_attachment_still_broadcasts_and_retries_without_duplicates() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::{Message as Frame, client::IntoClientRequest};

        let app = TestApp::boot_fixtures().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let service = campfire_kit::front::app_service(app.booted.router.clone());
        let shutdown = campfire_kit::front::Shutdown::when(std::future::pending());
        tokio::spawn(campfire_kit::front::serve_plain(
            listener,
            service,
            campfire_kit::front::Protocol::Http1,
            Default::default(),
            shutdown,
        ));
        let mut request = format!("ws://{address}/cable").into_client_request().unwrap();
        request.headers_mut().insert("origin", format!("http://{address}").parse().unwrap());
        request.headers_mut().insert("sec-websocket-protocol", "actioncable-v1-json".parse().unwrap());
        request.headers_mut().insert("cookie", david_cookie().parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        async fn next(socket: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>) -> Value {
            loop {
                let frame = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap();
                let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                if value["type"] != "ping" {
                    return value;
                }
            }
        }
        assert_eq!(next(&mut socket).await["type"], "welcome");
        let identifier = json!({"channel":"MobileRoomChannel","room_id":ALL_TALK}).to_string();
        socket.send(Frame::text(json!({"command":"subscribe","identifier":identifier}).to_string())).await.unwrap();
        assert_eq!(next(&mut socket).await["type"], "confirm_subscription");
        let path = format!("/api/v1/rooms/{ALL_TALK}/messages");
        let upload = || {
            Req::new(Method::POST, &path).multipart(
                &[("client_message_id", "corrupt-native-image")],
                ("attachment", "broken.png", "image/png", b"\x89PNG\r\n\x1a\ninvalid image"),
            )
        };
        let mut client = app.david();
        let response = client.write(upload()).await;
        assert_eq!(response.status, StatusCode::CREATED, "{}", response.text());
        let message_id = response.json()["id"].as_i64().unwrap();
        let event = next(&mut socket).await;
        assert_eq!(event["message"], json!({"type":"messages_changed","room_id":ALL_TALK,"message_id":message_id}));
        let blob = app
            .db()
            .read(move |conn| Ok(campfire_storage::Blob::attached(conn, "Message", message_id, "attachment").unwrap().unwrap()))
            .await
            .unwrap();
        assert!(web_messages::process_attachment(&app.booted.app, blob).await.is_err(), "the fixture must exercise processing failure");
        let retry = client.write(upload()).await;
        assert_eq!(retry.status, StatusCode::OK, "{}", retry.text());
        assert_eq!(retry.json()["id"], message_id);
        let list = client.get(&path).await;
        assert_eq!(list.json()["messages"].as_array().unwrap().iter().filter(|message| message["id"] == message_id).count(), 1);
        socket.close(None).await.unwrap();
    }

    #[tokio::test]
    async fn serializes_messages_and_scopes_idempotency() {
        let app = TestApp::boot_fixtures().await;
        let mut client = app.david();
        let me = client.get("/api/v1/me").await;
        assert_eq!(me.status, StatusCode::OK, "{}", me.text());
        assert_eq!(me.json()["user"]["id"], DAVID);
        let path = format!("/api/v1/rooms/{ALL_TALK}/messages");
        let post = || Req::new(Method::POST, &path).form(&[("body", "mobile hello"), ("client_message_id", "native-retry")]);
        let first = client.write(post()).await;
        assert_eq!(first.status, StatusCode::CREATED, "{}", first.text());
        let retry = client.write(post()).await;
        assert_eq!(retry.status, StatusCode::OK, "{}", retry.text());
        assert_eq!(first.json()["id"], retry.json()["id"]);
        assert_eq!(first.json()["body"]["plain_text"], "mobile hello");
        let mut other = app.anonymous();
        let login = other
            .write(
                Req::new(Method::POST, "/api/v1/session").form(&[("email_address", "jason@37signals.com"), ("password", "secret123456")]),
            )
            .await;
        assert_eq!(login.status, StatusCode::OK, "{}", login.text());
        let other_message = other.write(post()).await;
        assert_eq!(other_message.status, StatusCode::CREATED, "{}", other_message.text());
        assert_ne!(other_message.json()["id"], first.json()["id"]);

        assert!(first.json()["attachment"].is_null());
        let list = client.get(&path).await;
        assert_eq!(list.status, StatusCode::OK, "{}", list.text());
        assert!(list.json()["messages"].as_array().unwrap().iter().any(|message| message["id"] == first.json()["id"]));
        assert_eq!(client.get(&format!("/api/v1/rooms/{DIRECT_KEVIN_BENDER}/messages")).await.status, StatusCode::NOT_FOUND);
        let upload = client
            .write(
                Req::new(Method::POST, &path)
                    .multipart(&[("client_message_id", "mobile-file")], ("attachment", "note.txt", "text/plain", b"attachment contents")),
            )
            .await;
        assert_eq!(upload.status, StatusCode::CREATED, "{}", upload.text());
        assert_eq!(upload.json()["attachment"]["filename"], "note.txt");
        assert_eq!(upload.json()["attachment"]["byte_size"], 19);
        assert!(upload.json()["attachment"]["url"].as_str().unwrap().starts_with("http://campfire.test/rails/active_storage/"));
        app.db().write(|tx| Room::find(tx.conn(), ALL_TALK)?.revoke_from(tx, &[DAVID])).await.unwrap();
        assert_eq!(client.get(&path).await.status, StatusCode::NOT_FOUND);
    }
}
