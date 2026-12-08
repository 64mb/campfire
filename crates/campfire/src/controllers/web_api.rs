use campfire_db::{Account, Membership, Message, Search, User};
use campfire_kit::{Ctx, Result, StatusCode};
use serde_json::{Value, json};

use super::{mobile, presenters};
use crate::app::AppCtx;
use crate::concerns::{self, Before, before_actions, require_current_user};

pub fn requested(c: &Ctx) -> bool {
    c.current::<super::MatchedRoute>().is_some_and(|route| route.endpoint.starts_with("web_api#") || route.endpoint.starts_with("mobile#"))
}

pub fn no_content(c: &mut Ctx) -> Result {
    c.no_store();
    Ok(c.head(StatusCode::NO_CONTENT))
}

pub async fn bootstrap(c: &mut Ctx) -> Result {
    before_actions(c, Before::default().allow_unauthenticated_access()).await?;
    let (account, logo_attached) = c
        .app()
        .read(|conn| {
            let account = Account::first(conn)?;
            let logo_attached = match &account {
                Some(account) => presenters::attachments::attached_blob(conn, "Account", account.id, "logo")?.is_some(),
                None => false,
            };
            Ok((account, logo_attached))
        })
        .await?;
    let body = json!({
        "initialized": account.is_some(),
        "name": account.as_ref().map(|account| &account.name),
        "logo_url": c.url_for("/account/logo"),
        "logo_attached": logo_attached,
        "custom_styles": account.as_ref().and_then(|account| account.custom_styles.as_ref()),
        "voice_available": c.app().voice.as_ref().is_some_and(|voice| voice.is_available()),
        "vapid_public_key": c.app().vapid_public_key(),
        "editor_module_url": campfire_assets::javascript_path("lexxy.js"),
        "editor_stylesheet_url": campfire_assets::stylesheet_path("lexxy-editor.css"),
    });
    mobile::render(c, StatusCode::OK, body)
}

pub async fn room(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let (membership, room) = concerns::set_room(c).await?;
    let user = require_current_user(c)?.clone();
    let base_url = c.url_for("");
    let app = c.app().clone();
    let room_id = room.id;
    let data = c
        .app()
        .read(move |conn| {
            let presenter = presenters::Presenter::new(conn, &app, None);
            let members = room.users(conn)?.iter().map(|user| public_user(&app, &base_url, user)).collect::<Vec<_>>();
            Ok(json!({
                "id":room.id,
                "name":presenter.room_display_name(&room, Some(&user))?,
                "kind":mobile::room_kind(&room),
                "members":members,
                "can_administer":room.direct() || user.can_administer(Some(room.creator_id), false),
                "involvement":membership.involvement.map(|value| value.name()),
                "unread":membership.unread(),
            }))
        })
        .await?;
    if c.param_str("background") != Some("1") {
        concerns::remember_last_room_visited(c, room_id);
    }
    mobile::render(c, StatusCode::OK, json!({"room": data}))
}

pub async fn read_room(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let (membership, room) = concerns::set_room(c).await?;
    let user_id = membership.user_id;
    let room_id = room.id;
    let changed = c
        .app()
        .write(move |tx| {
            let Some(mut membership) = Membership::find_by_room_and_user(tx.conn(), room_id, user_id)? else { return Ok(false) };
            let changed = membership.unread();
            membership.read(tx)?;
            Ok(changed)
        })
        .await?;
    if changed {
        crate::channels::broadcasts::read_room(&c.app().cable, user_id, room_id);
    }
    no_content(c)
}

pub async fn users(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let query = c.param_str("q").map(str::to_owned);
    let users = c
        .app()
        .read_offloaded(move |conn| match query {
            Some(query) => User::active_filtered_by_ordered(conn, &query),
            None => User::active_ordered(conn),
        })
        .await?;
    let base_url = c.url_for("");
    let users = users.iter().map(|user| public_user(c.app(), &base_url, user)).collect::<Vec<_>>();
    mobile::render(c, StatusCode::OK, json!({"users":users}))
}

pub async fn user(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let user = super::users::find_user(c, "id").await?;
    let value = public_user(c.app(), &c.url_for(""), &user);
    mobile::render(c, StatusCode::OK, json!({"user":value}))
}

pub fn public_user(app: &crate::app::App, base_url: &str, user: &User) -> Value {
    let summary = presenters::user_json(&app.secrets, base_url, user);
    json!({
        "id": summary.id,
        "name": summary.name,
        "role": summary.role,
        "avatar_url": summary.avatar_url,
        "bio": user.bio,
        "status": user.status.name(),
    })
}

pub async fn account(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let account = super::accounts::current_account(c).await?;
    let can_administer = require_current_user(c)?.is_administrator();
    let account_id = account.id;
    let (users, logo_attached) = c
        .app()
        .read_offloaded(move |conn| {
            let users = presenters::accounts::account_users(conn, can_administer)?;
            let logo_attached = presenters::attachments::attached_blob(conn, "Account", account_id, "logo")?.is_some();
            Ok((users, logo_attached))
        })
        .await?;
    let base_url = c.url_for("");
    let users = users.iter().map(|user| public_user(c.app(), &base_url, user)).collect::<Vec<_>>();
    let data = json!({
        "id":account.id,
        "name":account.name,
        "logo_url":c.url_for(&presenters::accounts::fresh_account_logo_path(Some(&account), None)),
        "logo_attached":logo_attached,
        "join_code":account.join_code,
        "invite_url":c.url_for(&format!("/join/{}", account.join_code)),
        "restrict_room_creation_to_administrators":account.settings().restrict_room_creation_to_administrators(),
        "custom_styles":account.custom_styles,
        "can_administer":can_administer,
    });
    mobile::render(c, StatusCode::OK, json!({"account":data,"users":users}))
}

pub async fn profile(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let user = require_current_user(c)?.clone();
    let transfer_id = presenters::accounts::transfer_id(&c.app().secrets, user.id, c.now());
    let mut profile = public_user(c.app(), &c.url_for(""), &user);
    profile["email_address"] = json!(user.email_address);
    let (avatar_attached, (direct, shared)) = c
        .app()
        .read(move |conn| {
            let avatar_attached = presenters::attachments::attached_blob(conn, "User", user.id, "avatar")?.is_some();
            Ok((avatar_attached, presenters::accounts::profile_memberships(conn, &user)?))
        })
        .await?;
    let memberships = direct
        .into_iter()
        .chain(shared)
        .map(|membership| {
            json!({
                "room_id":membership.room_id,
                "name":membership.room_display_name,
                "involvement":membership.involvement,
                "direct":membership.direct,
            })
        })
        .collect::<Vec<_>>();
    mobile::render(
        c,
        StatusCode::OK,
        json!({"user":profile,"avatar_attached":avatar_attached,"memberships":memberships,"transfer_id":transfer_id}),
    )
}

pub async fn searches(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let user_id = require_current_user(c)?.id;
    let query = super::searches::query(c.param_str("q")).filter(|query| !query.trim().is_empty());
    let record = c.request.is_post();
    if record && query.is_none() {
        return mobile::render(c, StatusCode::UNPROCESSABLE_ENTITY, json!({"error":"query_required"}));
    }
    let base_url = c.url_for("");
    let app = c.app().clone();
    let searched = query.clone();
    let messages = c
        .app()
        .read_offloaded(move |conn| {
            let messages = searched.map(|query| Message::search_reachable(conn, user_id, &query)).transpose()?.unwrap_or_default();
            messages.iter().map(|message| mobile::message_json(conn, &app, &base_url, message)).collect::<campfire_db::Result<Vec<_>>>()
        })
        .await?;
    if record && let Some(query) = query {
        c.app().write(move |tx| Search::record(tx, user_id, &query).map(|_| ())).await?;
    }
    let recent_searches = c
        .app()
        .read(move |conn| Ok(Search::ordered_for_user(conn, user_id)?.into_iter().map(|search| search.query).collect::<Vec<_>>()))
        .await?;
    mobile::render(c, StatusCode::OK, json!({"messages":messages,"recent_searches":recent_searches}))
}

pub async fn clear_searches(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    let user_id = require_current_user(c)?.id;
    c.app().write(move |tx| Search::destroy_all_for_user(tx, user_id)).await?;
    no_content(c)
}

pub async fn message_response(c: &mut Ctx, message: Message) -> Result {
    let app = c.app().clone();
    let base_url = c.url_for("");
    let data = c.app().read(move |conn| mobile::message_json(conn, &app, &base_url, &message)).await?;
    mobile::render(c, StatusCode::OK, data)
}

pub async fn bots(c: &mut Ctx) -> Result {
    before_actions(c, Before::default()).await?;
    concerns::ensure_can_administer(c)?;
    let app = c.app().clone();
    let base_url = c.url_for("");
    let bots = c
        .app()
        .read_offloaded(move |conn| {
            User::active_bots_ordered(conn)?.iter().map(|user| {
            let bot = presenters::accounts::bot(conn, &app.secrets, user)?;
            let rooms = bot.rooms.iter().map(|room| json!({"id": room.id,"name":room.name})).collect::<Vec<_>>();
            Ok(json!({"user":public_user(&app, &base_url, user),"bot_key":bot.bot_key,"rooms":rooms,"webhook_url":user.webhook_url(conn)?}))
        }).collect::<campfire_db::Result<Vec<_>>>()
        })
        .await?;
    mobile::render(c, StatusCode::OK, json!({"bots":bots}))
}

pub fn validate_credentials(c: &mut Ctx) -> Result<()> {
    if !requested(c) {
        return Ok(());
    }
    let user = c.params.require("user")?;
    if ["name", "email_address", "password"]
        .into_iter()
        .all(|key| user.get(key).and_then(|value| value.as_str()).is_some_and(|value| !value.trim().is_empty()))
    {
        return Ok(());
    }
    campfire_kit::halt(mobile::render(c, StatusCode::UNPROCESSABLE_ENTITY, json!({"error":"credentials_required"}))?)
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::*;
    use crate::controllers::presenters::test_support::*;

    fn request(method: Method, path: &str, body: Value) -> Req {
        Req::new(method, path).header("content-type", "application/json").body(body.to_string())
    }

    #[tokio::test]
    async fn private_rooms_and_administration_require_the_existing_permissions() {
        let app = TestApp::boot_fixtures().await;
        let mut anonymous = app.anonymous();
        assert_eq!(anonymous.get("/api/v1/bootstrap").await.json()["initialized"], true);
        assert_eq!(anonymous.get("/api/v1/profile").await.status, StatusCode::UNAUTHORIZED);
        let mut david = app.david();
        assert_eq!(david.get(&format!("/api/v1/rooms/{DIRECT_KEVIN_BENDER}")).await.status, StatusCode::NOT_FOUND);
        assert!(david.get(&format!("/api/v1/users/{JASON}")).await.json()["user"]["email_address"].is_null());
        let forbidden = david
            .send(
                request(Method::PATCH, "/api/v1/profile", json!({"user":{"name":"Forged"}}))
                    .header("origin", "http://evil.test")
                    .header("sec-fetch-site", "cross-site"),
            )
            .await;
        assert_eq!(forbidden.status, StatusCode::UNPROCESSABLE_ENTITY);
        let mut member = app.anonymous();
        let response = member
            .write(request(Method::POST, "/api/v1/session", json!({"email_address":"kevin@37signals.com","password":"secret123456"})))
            .await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text());
        let response = member.write(request(Method::POST, "/api/v1/account/join_code", json!({}))).await;
        assert_eq!(response.status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn room_messages_search_and_boosts_use_one_data_model() {
        let app = TestApp::boot_fixtures().await;
        let mut david = app.david();
        let created =
            david.write(request(Method::POST, "/api/v1/rooms/closeds", json!({"room":{"name":"API room"},"user_ids":[DAVID,JASON]}))).await;
        assert_eq!(created.status, StatusCode::OK, "{}", created.text());
        let room_id = created.json()["room_id"].as_i64().unwrap();
        let room = david.get(&format!("/api/v1/rooms/{room_id}")).await;
        assert_eq!(room.json()["room"]["members"].as_array().unwrap().len(), 2);

        let messages_path = format!("/api/v1/rooms/{room_id}/messages");
        let created = david
            .write(request(Method::POST, &messages_path, json!({"body":"zanzibar at sunrise","client_message_id":"web-api-message"})))
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
        let id = created.json()["id"].as_i64().unwrap();
        let message_path = format!("{messages_path}/{id}");
        let boost_path = format!("{message_path}/boosts");
        let boost = david.write(request(Method::POST, &boost_path, json!({"boost":{"content":"Nice!"}}))).await;
        assert_eq!(boost.status, StatusCode::NO_CONTENT, "{}", boost.text());
        assert_eq!(david.get(&format!("{messages_path}?around={id}")).await.json()["messages"][0]["boosts"][0]["content"], "Nice!");
        let searched = david.write(request(Method::POST, "/api/v1/searches", json!({"q":"zanzibar"}))).await;
        assert_eq!(searched.status, StatusCode::OK, "{}", searched.text());
        assert_eq!(searched.json()["messages"][0]["id"], id);
        assert_eq!(searched.json()["recent_searches"][0], "zanzibar");

        let wrong_room = format!("/api/v1/rooms/{ALL_TALK}/messages/{id}/boosts");
        let response = david.write(request(Method::POST, &wrong_room, json!({"boost":{"content":"No"}}))).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND);
        let updated = david.write(request(Method::PATCH, &message_path, json!({"message":{"body":"updated body"}}))).await;
        assert_eq!(updated.status, StatusCode::OK, "{}", updated.text());
        assert_eq!(updated.json()["body"]["plain_text"], "updated body");
        assert_eq!(david.write(Req::new(Method::DELETE, &message_path)).await.status, StatusCode::NO_CONTENT);
        assert_eq!(david.get(&message_path).await.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn invitation_creates_a_cookie_session_and_rejects_reuse_by_signed_in_users() {
        let app = TestApp::boot_fixtures().await;
        let code = app.db().read(Account::first).await.unwrap().unwrap().join_code;
        let mut client = app.anonymous();
        assert_eq!(client.get("/api/v1/join/invalid").await.status, StatusCode::NOT_FOUND);
        let path = format!("/api/v1/join/{code}");
        assert_eq!(client.get(&path).await.status, StatusCode::OK);
        let body = json!({"user":{"name":"New member","email_address":"member@example.org","password":"another-password"}});
        let created = client.write(request(Method::POST, &path, body.clone())).await;
        assert_eq!(created.status, StatusCode::OK, "{}", created.text());
        assert_eq!(client.get("/api/v1/profile").await.json()["user"]["email_address"], "member@example.org");
        assert_eq!(client.write(request(Method::POST, &path, body)).await.status, StatusCode::CONFLICT);
    }
}
