//! `Accounts::Bots::KeysController` (reference/app/controllers/accounts/bots/keys_controller.rb).

use campfire_kit::{Ctx, Result};

use crate::app::AppCtx;
use crate::concerns::{self, Before};

/// `User.active_bots.find(params[:bot_id]).reset_bot_key`
pub async fn update(c: &mut Ctx) -> Result {
    concerns::before_actions(c, Before::default()).await?;
    concerns::ensure_can_administer(c)?;
    let mut bot = super::find_active_bot(c, "bot_id").await?;
    c.app().write(move |tx| bot.reset_bot_key(tx)).await?;
    if crate::controllers::web_api::requested(c) {
        return crate::controllers::web_api::no_content(c);
    }
    let location = c.url_for(&campfire_routes::account_bots());
    c.redirect_to(&location)
}
