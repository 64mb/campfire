use campfire_cable::{Channel, ChannelResult, Subscription};

use super::CableUser;

pub const OPEN_ROOMS_STREAM: &str = "web_open_rooms";

pub fn member_stream(user_id: i64) -> String {
    format!("web_rooms_for_user_{user_id}")
}

pub struct RoomsListChannel;

#[async_trait::async_trait]
impl Channel<CableUser> for RoomsListChannel {
    async fn subscribed(&mut self, sub: &mut Subscription<CableUser>) -> ChannelResult {
        sub.stream_from(OPEN_ROOMS_STREAM);
        sub.stream_from(member_stream(sub.current_user().id));
        Ok(())
    }
}
