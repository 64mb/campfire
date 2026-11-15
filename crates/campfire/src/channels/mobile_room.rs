//! structured room invalidations for native clients

use super::CableUser;
use campfire_cable::{Channel, ChannelResult, Subscription};
use campfire_db::{Database, Room};

pub fn stream_name(room_id: i64) -> String {
    format!("mobile_room_{room_id}")
}

pub struct MobileRoomChannel(pub Database);

#[async_trait::async_trait]
impl Channel<CableUser> for MobileRoomChannel {
    async fn subscribed(&mut self, sub: &mut Subscription<CableUser>) -> ChannelResult {
        let room_id = sub.param("room_id").as_ref().and_then(super::room::cast_id);
        let user_id = sub.current_user().id;
        let room = match room_id {
            Some(room_id) => self.0.read(move |conn| Room::find_for_user(conn, user_id, room_id)).await?,
            None => None,
        };
        match room {
            Some(room) => sub.stream_from(stream_name(room.id)),
            None => sub.reject(),
        }
        Ok(())
    }
}
