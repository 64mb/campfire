use campfire_db::{Membership, Room, User};
use campfire_kit::{Ctx, Error, Result, StatusCode, format, halt};
use serde_json::{Value, json};

use crate::app::AppCtx;
use crate::concerns::{self, Before};

async fn access(c: &mut Ctx) -> Result<(i64, i64, i64, bool)> {
    if !concerns::restore_authentication(c).await? {
        return halt(c.head(StatusCode::UNAUTHORIZED));
    }
    concerns::before_actions(c, Before::default().allow_unauthenticated_access()).await?;
    let session = concerns::current_session(c).ok_or(Error::Status(StatusCode::UNAUTHORIZED))?;
    let (session_id, user_id) = (session.id, session.user_id);
    let user = concerns::require_current_user(c)?;
    if !user.is_active() {
        return Err(Error::Status(StatusCode::FORBIDDEN));
    }
    let can_manage = user.is_administrator();
    let (_, room) = concerns::set_room(c).await?;
    Ok((room.id, user_id, session_id, can_manage))
}

fn json_response(c: &mut Ctx, value: Value) -> Result {
    c.set_header("cache-control", "no-store");
    Ok(c.render(StatusCode::OK, &format::JSON, value.to_string()))
}

pub async fn show(c: &mut Ctx) -> Result {
    let (room, user, session, can_manage) = access(c).await?;
    let enabled = c.app().read(move |conn| Room::voice_enabled(conn, room)).await?;
    let available = c.app().voice.as_ref().is_some_and(crate::voice::Voice::is_available);
    let peer_active = match (c.app().voice.as_ref(), c.param_str("peer_id")) {
        (Some(voice), Some(peer)) if available && enabled => {
            Some(voice.is_joined(room, user, session, peer).await.map_err(|_| Error::Status(StatusCode::SERVICE_UNAVAILABLE))?)
        }
        (_, Some(_)) => Some(false),
        _ => None,
    };
    let participants = match c.app().voice.as_ref() {
        Some(voice) if available && enabled => {
            voice.participants(room).await.map_err(|_| Error::Status(StatusCode::SERVICE_UNAVAILABLE))?
        }
        _ => Vec::new(),
    };
    let participants = c
        .app()
        .read(move |conn| {
            let mut result = Vec::new();
            for participant in participants {
                if Membership::find_by_room_and_user(conn, room, participant.user_id)?.is_none() {
                    continue;
                }
                if let Some(user) = User::find_by_id(conn, participant.user_id)?.filter(User::is_active) {
                    result.push(json!({"user_id":user.id,"slot":participant.slot,"name":user.name}));
                }
            }
            Ok(result)
        })
        .await?;
    let mut ice_servers: Vec<_> = c.app().config.voice_stun_url.iter().map(|url| json!({"urls":url})).collect();
    if enabled
        && available
        && let Some(relay) = c.app().voice_relay.as_ref()
    {
        let credentials = relay.credentials(room, user, session).map_err(Error::internal)?;
        ice_servers.push(serde_json::to_value(credentials).map_err(Error::internal)?);
    }
    json_response(
        c,
        json!({"enabled":enabled,"available":available,"can_manage":can_manage,"participants":participants,"ice_servers":ice_servers,"peer_active":peer_active}),
    )
}

pub async fn update(c: &mut Ctx) -> Result {
    let (room, _, _, can_manage) = access(c).await?;
    if !can_manage {
        return Err(Error::Status(StatusCode::FORBIDDEN));
    }
    let enabled = match c.params.get("enabled") {
        Some(campfire_kit::Param::Bool(enabled)) => *enabled,
        _ => return Err(Error::BadRequest("enabled must be a boolean".into())),
    };
    if enabled && c.app().voice.is_none() {
        return Err(Error::Status(StatusCode::SERVICE_UNAVAILABLE));
    }
    let app = c.app().clone();
    let admission = app.voice_admission.lock().await;
    c.app().write(move |tx| Room::set_voice_enabled(tx, room, enabled)).await?;
    if !enabled && let Some(voice) = app.voice.as_ref() {
        voice.evict_room(room).await.map_err(|_| Error::Status(StatusCode::SERVICE_UNAVAILABLE))?;
    }
    drop(admission);
    json_response(c, json!({"enabled":enabled}))
}

pub async fn join(c: &mut Ctx) -> Result {
    let (room, user, session, _) = access(c).await?;
    let app = c.app().clone();
    let admission = app.voice_admission.lock().await;
    let voice = app.voice.as_ref().ok_or(Error::Status(StatusCode::SERVICE_UNAVAILABLE))?;
    if !c.app().read(move |conn| still_authorized(conn, room, user, session)).await? {
        return Err(Error::NotFound);
    }
    let sdp = c
        .param_str("sdp")
        .filter(|sdp| !sdp.is_empty() && sdp.len() <= crate::voice::MAX_OFFER_BYTES)
        .ok_or_else(|| Error::BadRequest("missing or oversized SDP offer".into()))?;
    let joined = voice.join(room, user, session, sdp.to_owned()).await.map_err(|error| {
        use crate::voice::VoiceError;
        Error::Status(match error {
            VoiceError::InvalidOffer => StatusCode::UNPROCESSABLE_ENTITY,
            VoiceError::RoomFull | VoiceError::AlreadyJoined => StatusCode::CONFLICT,
            VoiceError::AtCapacity | VoiceError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })
    })?;
    drop(admission);
    json_response(c, json!({"id":joined.id,"sdp":joined.sdp,"slot":joined.slot}))
}

pub async fn leave(c: &mut Ctx) -> Result {
    let (room, user, session, _) = access(c).await?;
    let voice = c.app().voice.as_ref().ok_or(Error::Status(StatusCode::SERVICE_UNAVAILABLE))?;
    let peer = c.param_str("peer_id").ok_or(Error::NotFound)?;
    voice.leave(room, user, session, peer).await.map_err(|_| Error::Status(StatusCode::SERVICE_UNAVAILABLE))?;
    Ok(c.head(StatusCode::NO_CONTENT))
}

fn still_authorized(conn: &campfire_db::Connection, room: i64, user: i64, session: i64) -> campfire_db::Result<bool> {
    let mut query = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM sessions s
         JOIN users u ON u.id = s.user_id AND u.status = 0
         JOIN memberships m ON m.user_id = u.id
         JOIN voice_rooms v ON v.room_id = m.room_id
         WHERE s.id = ?1 AND u.id = ?2 AND m.room_id = ?3)",
    )?;
    Ok(query.query_row([session, user, room], |row| row.get::<_, bool>(0))?)
}

pub(crate) async fn monitor_access(app: std::sync::Weak<crate::app::AppState>) {
    let mut ticks = tokio::time::interval(std::time::Duration::from_secs(2));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        let Some(app) = app.upgrade() else { return };
        let Some(voice) = app.voice.as_ref() else { return };
        let _admission = app.voice_admission.lock().await;
        let mut identities = voice.identities().await.unwrap_or_default();
        let relay = app.voice_relay.as_ref();
        if let Some(relay) = relay {
            identities.extend(relay.identities().await.unwrap_or_default());
        }
        let candidates = identities.clone();
        let revoked = app
            .db
            .read(move |conn| {
                let mut revoked = Vec::new();
                for identity in candidates {
                    let allowed = still_authorized(conn, identity.room_id, identity.user_id, identity.session_id)?;
                    if !allowed {
                        revoked.push(identity);
                    }
                }
                Ok(revoked)
            })
            .await
            .unwrap_or(identities);
        if !revoked.is_empty() {
            let _ = voice.revoke(revoked.clone()).await;
        }
        if let Some(relay) = relay {
            let _ = relay.prune(&revoked).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controllers::presenters::test_support::*;
    use axum::http::Method;

    #[tokio::test]
    async fn voice_requires_a_session_and_room_membership() {
        let app = TestApp::boot_fixtures().await;
        let path = format!("/rooms/{ALL_TALK}/voice");
        assert_eq!(app.anonymous().get(&path).await.status, StatusCode::UNAUTHORIZED);

        let mut member = app.david();
        let response = member.get(&path).await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json()["available"], false);
        assert_eq!(response.json()["enabled"], false);
        assert_eq!(member.get(&format!("/rooms/{DIRECT_KEVIN_BENDER}/voice")).await.status, StatusCode::NOT_FOUND);

        let join = member.write(Req::new(Method::POST, &format!("{path}/join")).form(&[("sdp", "test")])).await;
        assert_eq!(join.status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
